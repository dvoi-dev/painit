#!/usr/bin/env python3
"""Benchmark Obsidian vs painit in a headless X11 session.

Runs inside the benchmark container. Measures cold start (window mapped and
vault usable), idle memory/CPU, warm search latency, and note-open latency.
"""

import argparse
import base64
import ctypes
import json
import os
import shutil
import signal
import socket
import struct
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

DISPLAY = os.environ.get("BENCH_DISPLAY", ":99")
VAULT = os.environ.get("BENCH_VAULT", "/vault")
VAULT_PRISTINE = os.environ.get("BENCH_VAULT_PRISTINE", "/vault-pristine")
PAINIT = os.environ.get("BENCH_PAINIT", "/usr/local/bin/painit")
OBSIDIAN = os.environ.get("BENCH_OBSIDIAN", "/usr/bin/obsidian")
HOME = os.environ.get("HOME", "/home/bench")
CDP_PORT = int(os.environ.get("BENCH_CDP_PORT", "9222"))
CLK_TCK = os.sysconf("SC_CLK_TCK")
NOTE_COUNT = int(os.environ.get("BENCH_NOTES", "2000"))

QUERIES = {
    "rare": "zephyrmarker00250",
    "common": "benchmark throughput",
    "phrase": "rare marker zephyrmarker",
}


def base_env():
    env = os.environ.copy()
    env["DISPLAY"] = DISPLAY
    env["XDG_SESSION_TYPE"] = "x11"
    env["XDG_CURRENT_DESKTOP"] = "openbox"
    env.setdefault("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")
    env["LIBGL_ALWAYS_SOFTWARE"] = "1"
    return env


# --------------------------------------------------------------------------
# X11 helpers
# --------------------------------------------------------------------------

def xdotool(*args, timeout=30):
    return subprocess.run(
        ["xdotool", *args], capture_output=True, text=True, timeout=timeout,
        env=base_env(),
    )


def window_ids(cls):
    result = xdotool("search", "--onlyvisible", "--class", cls)
    return [int(x) for x in result.stdout.split()]


def window_title(wid):
    result = xdotool("getwindowname", str(wid))
    return result.stdout.strip()


def wait_no_windows(cls, timeout=15):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if not window_ids(cls):
            return True
        time.sleep(0.05)
    return False


# --------------------------------------------------------------------------
# Process tree helpers
# --------------------------------------------------------------------------

def tree_pids(root):
    procs = {}
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        try:
            data = Path(f"/proc/{entry}/stat").read_text()
            rest = data[data.rfind(")") + 2:].split()
            procs[int(entry)] = int(rest[1])
        except (OSError, IndexError, ValueError):
            continue
    result = {root}
    changed = True
    while changed:
        changed = False
        for pid, ppid in procs.items():
            if ppid in result and pid not in result:
                result.add(pid)
                changed = True
    return result


def mem_kb(root):
    rss = 0
    pss = 0
    for pid in tree_pids(root):
        try:
            with open(f"/proc/{pid}/smaps_rollup") as f:
                for line in f:
                    if line.startswith("Rss:"):
                        rss += int(line.split()[1])
                    elif line.startswith("Pss:"):
                        pss += int(line.split()[1])
        except OSError:
            continue
    return rss, pss


def cpu_seconds(root):
    total = 0
    for pid in tree_pids(root):
        try:
            data = Path(f"/proc/{pid}/stat").read_text()
            rest = data[data.rfind(")") + 2:].split()
            total += int(rest[11]) + int(rest[12])
        except (OSError, IndexError, ValueError):
            continue
    return total / CLK_TCK


def kill_tree(proc, timeout=10):
    try:
        pgid = os.getpgid(proc.pid)
    except ProcessLookupError:
        return
    try:
        os.killpg(pgid, signal.SIGTERM)
    except ProcessLookupError:
        return
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            break
        time.sleep(0.05)
    else:
        try:
            os.killpg(pgid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            pass


def cleanup_app(app):
    name = "obsidian" if app == "obsidian" else "painit"
    subprocess.run(["pkill", "-x", name], capture_output=True)
    time.sleep(0.5)
    subprocess.run(["pkill", "-9", "-x", name], capture_output=True)
    time.sleep(0.3)


# --------------------------------------------------------------------------
# Minimal WebSocket client for Chrome DevTools Protocol
# --------------------------------------------------------------------------

class WS:
    def __init__(self, url, timeout=10):
        from urllib.parse import urlparse
        u = urlparse(url)
        self.sock = socket.create_connection((u.hostname, u.port), timeout=timeout)
        key = base64.b64encode(os.urandom(16)).decode()
        path = u.path + (("?" + u.query) if u.query else "")
        req = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {u.hostname}:{u.port}\r\n"
            "Upgrade: websocket\r\n"
            "Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            "Sec-WebSocket-Version: 13\r\n\r\n"
        )
        self.sock.sendall(req.encode())
        buf = b""
        while b"\r\n\r\n" not in buf:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise EOFError("handshake closed")
            buf += chunk
        header, rest = buf.split(b"\r\n\r\n", 1)
        if b" 101 " not in header.split(b"\r\n")[0]:
            raise RuntimeError(f"websocket handshake failed: {header!r}")
        self.buf = rest
        self.next_id = 0

    def _send_frame(self, opcode, data):
        header = bytearray([0x80 | opcode])
        mask = os.urandom(4)
        n = len(data)
        if n < 126:
            header.append(0x80 | n)
        elif n < 65536:
            header.append(0x80 | 126)
            header += struct.pack(">H", n)
        else:
            header.append(0x80 | 127)
            header += struct.pack(">Q", n)
        header += mask
        masked = bytes(b ^ mask[i % 4] for i, b in enumerate(data))
        self.sock.sendall(bytes(header) + masked)

    def send(self, text):
        self._send_frame(0x1, text.encode())

    def _read(self, n):
        while len(self.buf) < n:
            chunk = self.sock.recv(65536)
            if not chunk:
                raise EOFError("socket closed")
            self.buf += chunk
        out, self.buf = self.buf[:n], self.buf[n:]
        return out

    def recv(self):
        while True:
            b0, b1 = self._read(2)
            opcode = b0 & 0x0F
            length = b1 & 0x7F
            if length == 126:
                length = struct.unpack(">H", self._read(2))[0]
            elif length == 127:
                length = struct.unpack(">Q", self._read(8))[0]
            payload = self._read(length)
            if opcode == 0x1:
                return payload.decode()
            if opcode == 0x8:
                raise EOFError("close frame")
            if opcode == 0x9:
                self._send_frame(0xA, payload)

    def call(self, method, params=None, timeout=60):
        self.next_id += 1
        msg_id = self.next_id
        self.send(json.dumps({"id": msg_id, "method": method, "params": params or {}}))
        self.sock.settimeout(timeout)
        while True:
            msg = json.loads(self.recv())
            if msg.get("id") == msg_id:
                if "error" in msg:
                    raise RuntimeError(f"CDP error: {msg['error']}")
                return msg.get("result", {})

    def evaluate(self, expression, await_promise=True, timeout=60):
        result = self.call(
            "Runtime.evaluate",
            {
                "expression": expression,
                "awaitPromise": await_promise,
                "returnByValue": True,
            },
            timeout=timeout,
        )
        if "exceptionDetails" in result:
            raise RuntimeError(f"JS exception: {result['exceptionDetails']}")
        return result.get("result", {}).get("value")


def cdp_targets(port=CDP_PORT):
    with urllib.request.urlopen(f"http://127.0.0.1:{port}/json/list", timeout=1) as r:
        return json.load(r)


def wait_cdp_target(port=CDP_PORT, timeout=60):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            for target in cdp_targets(port):
                if target.get("type") == "page" and "obsidian" in target.get("url", ""):
                    return target
        except Exception:
            pass
        time.sleep(0.02)
    raise TimeoutError("Obsidian CDP target not available")


# --------------------------------------------------------------------------
# State reset
# --------------------------------------------------------------------------

def restore_vault():
    os.makedirs(VAULT, exist_ok=True)
    for entry in os.listdir(VAULT):
        path = os.path.join(VAULT, entry)
        if os.path.isdir(path) and not os.path.islink(path):
            shutil.rmtree(path)
        else:
            os.remove(path)
    for entry in os.listdir(VAULT_PRISTINE):
        src = os.path.join(VAULT_PRISTINE, entry)
        dst = os.path.join(VAULT, entry)
        if os.path.isdir(src):
            shutil.copytree(src, dst, symlinks=True)
        else:
            shutil.copy2(src, dst)


def reset_obsidian_state():
    config = os.path.join(HOME, ".config", "obsidian")
    shutil.rmtree(config, ignore_errors=True)
    os.makedirs(config, exist_ok=True)
    vault_id = "a1b2c3d4e5f60718"
    cfg = {
        "vaults": {
            vault_id: {
                "path": VAULT,
                "ts": int(time.time() * 1000),
                "open": True,
            }
        }
    }
    with open(os.path.join(config, "obsidian.json"), "w") as f:
        json.dump(cfg, f)


def reset_painit_state():
    for sub in (".config/painit", ".cache/painit", ".local/share/painit"):
        shutil.rmtree(os.path.join(HOME, sub), ignore_errors=True)
    runtime = os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")
    shutil.rmtree(os.path.join(runtime, "painit"), ignore_errors=True)


# --------------------------------------------------------------------------
# painit
# --------------------------------------------------------------------------

def painit_search(query, timeout=10):
    t0 = time.monotonic()
    result = subprocess.run(
        [PAINIT, "search", query, "--json", "--vault", VAULT],
        capture_output=True, text=True, timeout=timeout, env=base_env(),
    )
    elapsed = time.monotonic() - t0
    if result.returncode != 0:
        return None, elapsed, result.stderr
    try:
        return json.loads(result.stdout), elapsed, result.stderr
    except json.JSONDecodeError:
        return None, elapsed, result.stderr


def painit_wait_usable(timeout=120):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        payload, _, _ = painit_search(QUERIES["rare"], timeout=5)
        if payload and payload.get("hits"):
            return True
        time.sleep(0.02)
    return False


def painit_log_index_time(log_path, t0_wall):
    """Parse the `loaded vault index` log line timestamp relative to launch."""
    import re
    from datetime import datetime, timezone
    ansi = re.compile(r"\x1b\[[0-9;]*m")
    try:
        with open(log_path, "r", errors="replace") as f:
            for line in f:
                if "loaded vault index" in line:
                    clean = ansi.sub("", line)
                    stamp = clean.split("Z", 1)[0]
                    dt = datetime.fromisoformat(stamp).replace(tzinfo=timezone.utc)
                    return dt.timestamp() - t0_wall
    except Exception:
        pass
    return None


# --------------------------------------------------------------------------
# Obsidian
# --------------------------------------------------------------------------

def obsidian_launch_cmd():
    return [
        OBSIDIAN,
        "--no-sandbox",
        "--disable-gpu",
        f"--remote-debugging-port={CDP_PORT}",
    ]


def obsidian_wait_usable(ws, timeout=120):
    """Wait until metadata cache knows every note and link resolution is done."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            ready = ws.evaluate(
                "(() => {"
                "  if (typeof app === 'undefined' || !app.metadataCache || !app.workspace"
                "      || !app.workspace.layoutReady) return null;"
                "  const mc = app.metadataCache;"
                "  const files = app.vault.getMarkdownFiles();"
                "  const cached = Object.keys(mc.fileCache || {}).length;"
                "  const resolved = Object.keys(mc.resolvedLinks || {}).length;"
                "  return {files: files.length, cached, resolved,"
                "          inProgress: mc.inProgressTaskCount || 0};"
                "})()",
                timeout=5,
            )
            if (ready and ready.get("files", 0) >= NOTE_COUNT
                    and ready.get("cached", 0) >= NOTE_COUNT
                    and ready.get("resolved", 0) >= NOTE_COUNT
                    and ready.get("inProgress", 1) == 0):
                return True
        except Exception:
            pass
        time.sleep(0.02)
    return False


def obsidian_search_once(ws, query, timeout=30):
    js = (
        "(() => {"
        "  const v = app.workspace.getLeavesOfType('search')[0].view;"
        "  const q = v.queue;"
        f"  const query = {json.dumps(query)};"
        "  const origStart = q.start.bind(q);"
        "  return new Promise((resolve) => {"
        "    const t0 = performance.now();"
        "    q.start = (opts) => {"
        "      const origStop = opts.onStop;"
        "      opts.onStop = () => {"
        "        if (origStop) origStop();"
        "        q.start = origStart;"
        "        resolve({ms: performance.now() - t0,"
        "                 txt: v.resultCountEl ? v.resultCountEl.textContent : null});"
        "      };"
        "      return origStart(opts);"
        "    };"
        "    v.setQuery(query);"
        "  });"
        "})()"
    )
    return ws.evaluate(js, timeout=timeout)


def obsidian_open_once(ws, note, timeout=30):
    path = f"folder-{note % 20:02d}/Note {note:05d}.md"
    js = (
        "(() => {"
        f"  const path = {json.dumps(path)};"
        "  const file = app.vault.getAbstractFileByPath(path);"
        "  if (!file) return Promise.resolve({error: 'no file', path});"
        "  const t0 = performance.now();"
        "  const leaf = app.workspace.getLeaf(false);"
        "  return Promise.resolve(leaf.openFile(file, {active: true}))"
        "    .then(() => new Promise((resolve) => {"
        "      const check = () => {"
        "        const f = leaf.view && leaf.view.file;"
        "        if (f && f.path === path) {"
        "          resolve({ms: performance.now() - t0, path: f.path});"
        "        } else if (performance.now() - t0 > 10000) {"
        "          resolve({ms: performance.now() - t0, timeout: true});"
        "        } else { setTimeout(check, 1); }"
        "      };"
        "      check();"
        "    }));"
        "})()"
    )
    return ws.evaluate(js, timeout=timeout)


class PixelSampler:
    """Samples a grid of pixels from an X11 window via libX11."""

    def __init__(self):
        self.lib = ctypes.CDLL("libX11.so.6")
        self.lib.XOpenDisplay.restype = ctypes.c_void_p
        self.lib.XOpenDisplay.argtypes = [ctypes.c_char_p]
        self.lib.XGetImage.restype = ctypes.c_void_p
        self.lib.XGetImage.argtypes = [
            ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
            ctypes.c_uint, ctypes.c_uint, ctypes.c_ulong, ctypes.c_int,
        ]
        self.lib.XGetPixel.restype = ctypes.c_ulong
        self.lib.XGetPixel.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int]
        self.lib.XDestroyImage.argtypes = [ctypes.c_void_p]
        self.dpy = self.lib.XOpenDisplay(DISPLAY.encode())

    def sample(self, wid, x, y, w, h, cols=32, rows=16):
        img = self.lib.XGetImage(self.dpy, wid, x, y, w, h, 0xFFFFFFFF, 2)
        if not img:
            return None
        values = []
        for r in range(rows):
            for c in range(cols):
                px = int(c * (w - 1) / max(cols - 1, 1))
                py = int(r * (h - 1) / max(rows - 1, 1))
                values.append(self.lib.XGetPixel(img, px, py))
        self.lib.XDestroyImage(img)
        return values


def window_geometry(wid):
    out = xdotool("getwindowgeometry", "--shell", str(wid)).stdout
    geo = {}
    for line in out.splitlines():
        if "=" in line:
            key, value = line.split("=", 1)
            geo[key] = int(value)
    return geo


# --------------------------------------------------------------------------
# Session: start app, measure startup, idle, search, open
# --------------------------------------------------------------------------

def start_app(app):
    restore_vault()
    cleanup_app(app)
    if app == "obsidian":
        reset_obsidian_state()
        cls = "obsidian"
        cmd = obsidian_launch_cmd()
    else:
        reset_painit_state()
        cls = "painit"
        cmd = [PAINIT, VAULT]

    wait_no_windows(cls, timeout=10)
    env = base_env()
    log_path = f"/tmp/bench-{app}-startup.log"
    log = open(log_path, "wb")

    watcher = subprocess.Popen(
        ["xdotool", "search", "--sync", "--onlyvisible", "--class", cls],
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env,
    )
    t0 = time.monotonic()
    t0_wall = time.time()
    proc = subprocess.Popen(
        cmd, env=env, stdout=log, stderr=log, start_new_session=True,
    )
    try:
        watcher.wait(timeout=120)
    except subprocess.TimeoutExpired:
        watcher.kill()
        kill_tree(proc)
        log.close()
        raise RuntimeError(f"{app}: window did not appear (log {log_path})")
    t_window = time.monotonic() - t0

    ws = None
    if app == "obsidian":
        target = wait_cdp_target(timeout=120)
        ws = WS(target["webSocketDebuggerUrl"])
        usable = obsidian_wait_usable(ws, timeout=120)
    else:
        usable = painit_wait_usable(timeout=120)
    t_usable = time.monotonic() - t0
    if not usable:
        kill_tree(proc)
        log.close()
        raise RuntimeError(f"{app}: vault never became usable")

    return {
        "app": app,
        "proc": proc,
        "ws": ws,
        "log": log,
        "log_path": log_path,
        "cls": cls,
        "t0": t0,
        "t0_wall": t0_wall,
        "window_s": t_window,
        "usable_s": t_usable,
    }


def stop_app(session):
    ws = session.get("ws")
    if ws is not None:
        try:
            ws.sock.close()
        except Exception:
            pass
    kill_tree(session["proc"])
    session["log"].close()
    cleanup_app(session["app"])
    wait_no_windows(session["cls"], timeout=10)


def wait_quiet(session, threshold_pct=5.0, quiet_intervals=2, max_seconds=90):
    """Wait until the process tree's CPU use stays below a threshold.

    Returns the monotonic time when the quiet period began, or None.
    """
    proc = session["proc"]
    deadline = time.monotonic() + max_seconds
    quiet = 0
    quiet_start = None
    while time.monotonic() < deadline:
        c0 = cpu_seconds(proc.pid)
        time.sleep(1.0)
        c1 = cpu_seconds(proc.pid)
        pct = (c1 - c0) * 100.0
        if pct < threshold_pct:
            if quiet == 0:
                quiet_start = time.monotonic() - 1.0
            quiet += 1
            if quiet >= quiet_intervals:
                return quiet_start
        else:
            quiet = 0
            quiet_start = None
    return None


def measure_idle(session, idle_seconds, settle_seconds=5):
    proc = session["proc"]
    time.sleep(settle_seconds)
    cpu0 = cpu_seconds(proc.pid)
    time.sleep(idle_seconds)
    cpu1 = cpu_seconds(proc.pid)
    rss, pss = mem_kb(proc.pid)
    return {
        "rss_mb": rss / 1024.0,
        "pss_mb": pss / 1024.0,
        "idle_cpu_pct": (cpu1 - cpu0) / idle_seconds * 100.0,
        "processes": len(tree_pids(proc.pid)),
    }


def measure_search(session, repeats=12):
    app = session["app"]
    out = {}
    for name, query in QUERIES.items():
        times = []
        hits = None
        for _ in range(repeats):
            if app == "obsidian":
                value = obsidian_search_once(session["ws"], query)
                times.append(value["ms"])
                hits = value.get("txt")
            else:
                payload, elapsed, _ = painit_search(query)
                if payload is None:
                    raise RuntimeError(f"painit search failed for {query}")
                times.append(elapsed * 1000.0)
                hits = len(payload.get("hits", []))
        times_sorted = sorted(times)
        out[name] = {
            "median_ms": times_sorted[len(times_sorted) // 2],
            "min_ms": times_sorted[0],
            "max_ms": times_sorted[-1],
            "hits": hits,
        }
    return out


def measure_open(session, repeats=8):
    app = session["app"]
    notes = [20, 420, 820, 1220, 1620, 220, 620, 1020]
    times = []
    if app == "obsidian":
        for note in notes[:repeats]:
            value = obsidian_open_once(session["ws"], note)
            times.append(value["ms"])
    else:
        ids = window_ids("painit")
        if not ids:
            raise RuntimeError("painit window missing for open benchmark")
        wid = ids[0]
        geo = window_geometry(wid)
        sampler = PixelSampler()
        x = geo["X"] + geo["WIDTH"] // 4
        y = geo["Y"] + geo["HEIGHT"] // 4
        w = geo["WIDTH"] // 2
        h = geo["HEIGHT"] // 2
        base = sampler.sample(wid, x, y, w, h)
        for note in notes[:repeats]:
            t0 = time.monotonic()
            subprocess.run(
                [PAINIT, VAULT, f"Note {note:05d}"],
                capture_output=True, text=True, timeout=30, env=base_env(),
            )
            changed = None
            while time.monotonic() - t0 < 5:
                cur = sampler.sample(wid, x, y, w, h)
                if cur is not None:
                    diff = sum(1 for a, b in zip(base, cur) if a != b)
                    if diff > len(base) * 0.05:
                        changed = (time.monotonic() - t0) * 1000.0
                        base = cur
                        break
                time.sleep(0.002)
            if changed is None:
                changed = 5000.0
            times.append(changed)
            time.sleep(0.3)
    times_sorted = sorted(times)
    return {
        "median_ms": times_sorted[len(times_sorted) // 2],
        "min_ms": times_sorted[0],
        "max_ms": times_sorted[-1],
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--app", choices=["obsidian", "painit"], required=True)
    parser.add_argument("--trials", type=int, default=3)
    parser.add_argument("--idle", type=int, default=10)
    parser.add_argument("--search-repeats", type=int, default=12)
    parser.add_argument("--open-repeats", type=int, default=8)
    parser.add_argument("--out", default=None)
    args = parser.parse_args()

    results = {"app": args.app, "trials": [], "search": None, "open": None}
    for i in range(args.trials):
        print(f"[{args.app}] trial {i + 1}/{args.trials}", flush=True)
        session = start_app(args.app)
        try:
            quiet_start = wait_quiet(session)
            quiet_s = (quiet_start - session["t0"]) if quiet_start else None
            idle = measure_idle(session, args.idle)
            trial = {
                "window_s": session["window_s"],
                "usable_s": session["usable_s"],
                "quiet_s": quiet_s,
                **idle,
            }
            if args.app == "painit":
                idx = painit_log_index_time(session["log_path"], session["t0_wall"])
                if idx is not None:
                    trial["index_log_s"] = idx
            print("  ", json.dumps(trial), flush=True)
            results["trials"].append(trial)

            if i == args.trials - 1:
                results["search"] = measure_search(session, args.search_repeats)
                print("  search:", json.dumps(results["search"]), flush=True)
                results["open"] = measure_open(session, args.open_repeats)
                print("  open:", json.dumps(results["open"]), flush=True)
        finally:
            stop_app(session)

    if args.out:
        with open(args.out, "w") as f:
            json.dump(results, f, indent=2)
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()

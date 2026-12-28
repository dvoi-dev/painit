# Obsidian vs painit benchmark harness

Reproduces the numbers in
[`docs/performance/obsidian-vs-painit.md`](../../docs/performance/obsidian-vs-painit.md).

The harness runs both apps in one container under Xvfb with software rendering,
so both see the same CPU, memory, and display server.

## Files

| File | Purpose |
| --- | --- |
| `Containerfile` | Debian 13 image with Xvfb, Mesa lavapipe, and Obsidian 1.16.2 |
| `gen_vault.py` | Deterministic Obsidian-compatible vault generator |
| `bench.py` | Startup, idle, search, and note-open measurements for one app |
| `run_all.sh` | Runs both apps against the 2,000 and 10,000 note vaults |
| `report.py` | Formats two result JSON files as a Markdown table |

## Steps

1. Download Obsidian 1.16.2 into this directory:

   ```bash
   curl -L -o obsidian.deb \
     https://github.com/obsidianmd/obsidian-releases/releases/download/v1.16.2/obsidian_1.16.2_amd64.deb
   ```

2. Build the image:

   ```bash
   podman build -t painit-bench .
   ```

3. Build painit in release mode. On a host without the native build
   dependencies, use the project's dev container or install `pkg-config` and
   the fontconfig/freetype/X11/Wayland/Vulkan development packages.

4. Generate the vaults:

   ```bash
   python3 gen_vault.py vault-2000 --notes 2000
   cp -a vault-2000 vault-pristine
   python3 gen_vault.py vault-10000 --notes 10000
   cp -a vault-10000 vault-10000-pristine
   mkdir -p vault results
   ```

5. Start the container with the harness, vaults, and release binary mounted:

   ```bash
   podman run -d --name bench-run --init --userns=keep-id:uid=1000,gid=1000 \
     --shm-size=1g \
     -v "$PWD":/bench:z \
     -v "$PWD/vault-pristine":/vault-pristine:ro,z \
     -v "$PWD/vault":/vault:z \
     -v /path/to/painit/target/release/painit:/usr/local/bin/painit:ro,z \
     localhost/painit-bench sleep infinity
   ```

6. Start Xvfb and a window manager inside the container:

   ```bash
   podman exec bench-run bash -lc '
     export DISPLAY=:99 XDG_RUNTIME_DIR=/tmp/rt LIBGL_ALWAYS_SOFTWARE=1
     mkdir -p /tmp/rt && chmod 700 /tmp/rt
     nohup Xvfb :99 -screen 0 1600x1000x24 -nolisten tcp -dpi 96 >/tmp/xvfb.log 2>&1 &
     sleep 1
     nohup openbox --sm-disable >/tmp/openbox.log 2>&1 &
   '
   ```

7. Run the benchmarks:

   ```bash
   podman exec bench-run bash /bench/run_all.sh
   ```

8. Format a pair of results:

   ```bash
   python3 report.py results/obsidian-2000.json results/painit-2000.json
   ```

## Notes

- `bench.py` resets both apps' user state and restores the vault from the
  pristine copy before every trial.
- Obsidian is launched with `--no-sandbox --disable-gpu
  --remote-debugging-port=9222`; the harness drives it through the Chrome
  DevTools Protocol.
- painit is queried through its single-instance socket (`painit search`), which
  includes the 50 ms UI poll interval. See the report for why this matters.

# noura – Orbs: geplante Agenten, Trigger, Run-Leases

[← noura](../README.md)

**Zweck**: Benannte Agenten im Workspace mit Instruktionen, Gedächtnis und Zeitplan- oder Event-Triggern.

**Dateien**: crates/app-core/src/ai/orbs.rs, ai/orbs/, crates/app-core/src/ai/run/lease.rs; crates/orb-runtime (Sandbox-Trait, Egress-Proxy, Toolchains, Browser); crates/sync-store-postgres/migrations/0016_run_leases.sql. Doku: ai-runtime.md "Orbs", "Run leases"; docs/architecture/orb-runtime.md; v1.md "Orbs".

## Aufbau

`Orbs/<name>/<name>.md` (Instruktionen, Capabilities: tools, reads, writes, network, approval), dazu `Memory.md`, `Heartbeat.md` und ein Ordner `Runs/` mit Run-Records. Jeder Orb hat einen eigenen Chat-Thread.

## Trigger

- Werden alle 30 s geprüft, sofort bei einem Plugin-Event.
- Ein verpasster Zeitplan wird einmal nachgeholt.
- Ein Trigger-Schlüssel im Record verhindert doppelte Ausführung, maximal 20 Runs pro Orb und Stunde.
- Events aus einem Orb-Tool-Call starten keinen Orb (Schleifenschutz).
- Nach 7 Tagen Inaktivität des Nutzers werden die Trigger angehalten.

## Leases (bei Sync)

Nur ein Gerät führt einen Run aus. Der Server ordnet die Lease-Records. Erneuerung alle 15 s mit TTL 60. Externe Calls warten, wenn die letzte akzeptierte Erneuerung älter als 45 s ist. Jedes Gerät wartet "Rang × 5 s", bevor es den ersten Record schreibt. Zwei Records in derselben Epoche führen zu `run_lease_forked`.

~~~sql
-- 0016_run_leases.sql (gekürzt)
CREATE TABLE run_leases (
  workspace BYTEA NOT NULL, lease BYTEA NOT NULL, account BYTEA NOT NULL,
  epoch BIGINT NOT NULL, holder BYTEA, state SMALLINT NOT NULL,
  record BYTEA NOT NULL, written_at BIGINT NOT NULL, ttl INTEGER NOT NULL,
  request BYTEA, PRIMARY KEY (workspace, account, lease));
~~~

## Sandbox (orb-runtime.md)

Befehle laufen in einer Sandbox (`mxc-sdk` hinter einem `Sandbox`-Trait) auf einer Kopie des Workspaces. Änderungen werden revisionsgeprüft zurückgeschrieben. Netzwerk geht nur über einen Egress-Proxy mit Host-Allowlist. Jeder Orb hat einen eigenen Browser mit privatem Profil.

## Übernahme in einen anderen Stack

- **Direkt übernehmbar**: Das Lease-Muster (holder, epoch, ttl, Erneuerung, Rang-Verzögerung) für verteilte Jobs, ein Trigger-Schlüssel als Unique-Constraint gegen Doppelausführung, ein Rate-Limit pro Agent und Stunde sowie der Schleifenschutz.
- **Anpassen**: Job-Scheduling über die Bordmittel der Plattform (Queue, Cron, Background-Worker). Sandbox und Egress-Proxy hängen stark vom Betriebssystem ab, nur das Konzept ist übertragbar.

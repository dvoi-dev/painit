# Roadmap

Work still to come, as one ordered list: the numbers are the order to do it in,
and each step lists the sub-points that finish it. Remove a sub-point in the PR
that finishes it, and the step once its last sub-point is gone. Steps further
down assume the ones above them, so localized strings and other packages wait
for the feature set they cover.

1. **Linux release and stability.** What is left before Linux is called finished.
   - Manual check of IME input, HiDPI, and clean shutdown on Wayland and X11
   - Verify on a display that a PDF page, a formula, and a Mermaid scene paint
     without blur or misalignment at 1x and HiDPI
     ([ADR-0005](adr/0005-rich-content-rendering-dependencies.md))
   - Measure and record binary size and cold start with the PDF, math, and
     Mermaid engines enabled
   - Record timings for the rich-content probe corpus
2. **Headless CLI and MCP mode.** The query and write commands and the MCP
   server should work with no window open and on a machine without a desktop
   environment, for example over SSH, in a container, or from a cron job.
   - Open a vault folder without a window and answer from an index built on
     disk, reusing the index cache, so `search`, `backlinks`, `frontmatter`,
     and `bases` give the same answers as a live window
   - Keep one command set and one output for both paths: talk to the running
     window when one answers, fall back to the headless session when none does,
     and offer an explicit flag that never looks for a window
   - Run the MCP server headless the same way, instead of failing every tool
     call while no window is open
   - Keep writes behind the per-vault access and write settings, compared
     against the disk like the app does, with history kept
   - Document in [agent-access.md](user/agent-access.md) what a headless
     session cannot show, such as live plugin transforms and open-note state
   - Start no GPUI or display code on this path, so a missing display server
     cannot fail the command
3. **Remote sync server and service.** Self-hosted, so a vault stays a folder
   its owner controls; a service of its own, not cloud sync, and no accounts.
   It needs an ADR before the first crate boundary is fixed.
   - A sync service that stores a vault's files and serves them to clients over
     HTTPS, authenticated with a per-vault token
   - A desktop sync client that pushes local changes, pulls remote ones, and
     keeps local history so a conflict never loses text
   - End-to-end encryption of synced files on top of the age vault key, so the
     service only ever stores ciphertext
   - Conflicts when the same note is edited on two machines, plus renames,
     deletes, attachments, and PDF annotation sidecars
   - Packaging and a user guide page: run the service as a binary or container,
     and connect a vault to it
4. **PDF annotations.** The follow-ups left open in
   [ADR-0013](adr/0013-pdf-annotation-sidecar.md).
   - Remove the annotation sidecar when the last annotation is deleted
   - Refresh annotations when the sidecar changes on disk
   - Move the sidecar when PDF files become renameable
   - Reconcile two windows that annotate the same PDF
5. **Encryption.** The follow-ups left open in
   [ADR-0008](adr/0008-client-side-note-encryption.md).
   - Export and import the vault key, with optional recovery codes
   - Encrypt attachments and folders as a unit and hide them from the
     attachment list
6. **Localized interface**, starting with German (English-only until then).
   - German strings, once the features above exist
   - Other languages after German, if they are wanted
7. **Windows and macOS packages** (Linux remains the primary focus first).
   - Build and package painit for Windows and macOS
   - Verify fractional HiDPI, IME input, and parity with Linux
     ([ADR-0002](adr/0002-desktop-gui-framework-selection.md))
8. **Design update** (not allowed to work on until the owner allows it).
   - Owner-approved design pass over the interface

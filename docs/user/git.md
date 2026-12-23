# Git manager

The **Git** core plugin is enabled by default. It tracks the vault in a Git
repository, shows working-tree changes, commits every vault change with one
message, and browses a note's version history with diffs and restore.

## Requirements

painit runs the `git` executable installed on your system for repository
operations. If Git is not installed, the manager reports that status is
unavailable; installing Git makes it available. Your repository-local Git
configuration applies, including the `user.name` and `user.email` that Git
requires before it can create a commit.

## Opening the Git manager

- Click the Git branch icon in the activity rail.
- Run **Git: Open Git manager** (`git:open`), **Git: Show file history**
  (`git:show-file-history`), or **Git: Commit all changes** (`git:commit`)
  from the Command Palette (`Mod+P`).
- Run **Git: Initialize repository** (`git:init`) to create a repository in
  the vault root.

The manager opens as a modal; press `Esc` or **Close** to dismiss it. The
**Git** core plugin can be disabled in **Settings → Core plugins**. While it
is disabled, its commands and activity-rail button are hidden.

## Repository and changes

When the vault is inside a Git repository, its own or an enclosing one, the
manager header shows the current branch and the `HEAD` commit. A repository
without commits shows **No commits yet**. A vault nested inside a larger
repository lists and commits only paths below the vault folder.

For a vault without a repository, the left column has **Initialize
repository**. For an initialized repository it lists changed paths with a
status badge (`A` added, `M` modified, `D` deleted, `R` renamed, `U`
untracked, `!` conflicted). Clicking a changed note opens it in the editor
and closes the manager.

Type a message in **Commit all changes** and click **Commit changes** or
press `Enter`. painit stages every change below the vault (`git add -A`),
commits it, and refreshes the status and history. Unsaved editor drafts are
not committed until you save them. While a note still has a merge
conflict, painit names it and does not commit; edit the conflict markers out
first. Once every conflict is resolved, the commit finishes the merge. If Git says there is nothing to commit or
your identity is missing, the message appears in the status bar.

## Per-note version history and diffs

The right column shows version history for the active note:

- **Uncommitted changes** compares the note's `HEAD` version with the
  working-tree file, including untracked notes as additions.
- Each commit row lists the summary, short id, author, and time. Selecting it
  shows the diff between that commit and its parent, with added lines in
  green, removed lines in red, context lines, hunk headers, and old/new line
  numbers.
- **Restore this version** loads the selected commit's content into the
  editor as an unsaved change. Save the note to keep it, or discard it.

**Refresh** reloads the repository status, history, and diff. Renamed files
follow across history through Git's rename tracking.

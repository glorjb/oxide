# Scheduled tasks on the server — design

Date: 2026-12-09 · Builds on: `feat/server-sync` (PR glorjb/oxide#1)

## Intent

The user now has an always-on server as OXIDE's home base. They want recurring tasks
("scheduled agents") to keep running while the PC is off, and to see and manage them from the
phone. Some tasks must still run on the PC, because they work in PC projects.

## Today

- `ScheduledAgent { id, name, schedule, prompt, repo_path, driver, enabled, last_run_at, last_summary }`
  is stored in the machine's kv (`scheduled_agents`). It is never synced.
- The daemon checks every 60 s (`tick_schedules`) and runs each due task as a new `[SCHED] <name>`
  chat (auto-edit, no worktree). The result chats already sync like any chat.
- `daily HH:MM` and cron lines are matched against the **running machine's local clock**
  (`chrono::Local`). The PC is on British Columbia time and the server on Europe/Berlin, 9 hours apart.
- Only the desktop app can edit tasks (`/api/schedules`); the phone has no screen for them.
- When a task finishes there is a Windows pop-up only. ntfy alerts fire for every chat that finishes,
  on every machine with a topic, including chats that only synced in, so with ntfy set on both
  machines each alert would come twice.

## Goals

- Every task has a **home**, Server or PC, like chats (`home: Option<ChatHome>`). Only the
  home machine runs it.
- The task list is the same on PC and server: it syncs over the existing peer link.
- New tasks default to **Server**. Existing tasks become PC tasks when they are first loaded on the
  PC (the same way `pin_homes` pins old chats).
- A task can be moved between machines from the desktop and the phone. A move clears its folder
  when the folder belongs to the other machine (the receiving machine picks its own: the server's
  work root, the PC's home folder), the same rule as chat moves.
- The phone gets a **Schedules** screen: list (name, timing, runs on, enabled, last run and
  summary), add, edit, enable/disable, run now, delete, move.
- **Time zone per task.** Each task stores the IANA time zone it was written in (`tz`), sent by
  the client that saves it (the browser's `Intl.DateTimeFormat().resolvedOptions().timeZone`).
  `daily` and cron times are matched in that zone. Tasks without `tz` keep today's behaviour
  (the running machine's local time).
- **Alerts:** "finished", "error" and "needs approval" alerts never come twice for one event
  (see decision 4). Scheduled runs use these same alerts (they are chats); no new alert type.

## Non-goals

- Catching up runs that were missed while the home machine was off. A PC task due while the PC
  is off is skipped, as today. The phone shows "last run" so the user can see it.
- Running a task on the other machine when its home is offline.
- New schedule syntax. The existing `every Nm/Nh`, `daily HH:MM` and 5-field cron stay.
- Editing a task on a machine that is not its home while the link is down (see Sync).

## Anti-goals

- A task that runs on both machines, or twice, after a sync or a move.
- A task firing at the wrong hour because the server and the PC sit in different time zones.

## Approaches

- **A. Each task has a home; the list syncs (chosen).** Matches how chats already work and lets
  PC-project tasks stay on the PC. Costs a sync path and a phone screen.
- **B. All tasks live on the server.** Simpler, but tasks could no longer work in PC folders;
  ruled out because the user has tasks that must run on the PC.

## Sync

- The peer link gets one new frame, `Schedules { list: Vec<ScheduledAgent>, at }`, carrying the whole list
  (it is small). A machine sends it on connect and after every local change.
- Each task carries `updated_at`. On receipt, per task id: the newer `updated_at` wins. Deletions
  leave a tombstone (`deleted_at`) kept like chat tombstones, so a deleted task does not come back.
- `last_run_at` / `last_summary` are written only by the home machine, and that write bumps
  `updated_at`, so the run result reaches the other machine.
- Edits from the non-home machine are allowed while the link is up (they are just newer). While it
  is down, the API refuses edits to tasks homed on the other machine with 409 "<X> is offline",
  matching chat moves; creating a new task for the offline machine is refused the same way.

## Security

- A task's prompt runs unattended, so a task created or changed through the link is capped at
  auto-edit (as runs already are) and its folder must lie inside the receiving machine's default
  folder, the same rule as chats created through the link.

## Decisions from the builder check (author's calls)

1. **Runs in progress.** `last_run_at` is stamped when a run *starts* (`every 30m` measures start
   to start) and a `running: bool` is set until it ends; `tick_schedules` never starts a task that
   is running. A move is refused while the task runs ("this task is running; wait for it"),
   as chat moves are when busy.
2. **Folders follow the chat rule exactly.** Tasks get a `parked_repo_path`. Moving away parks the
   current folder; moving back restores it. A task with no folder on the PC uses the home folder,
   on the server its own folder under the work root (`<work>/sched-<slug>-<id8>`).
3. **Run now** works from either machine: on the home it runs; otherwise a `RunSchedule { id }`
   frame forwards it; with the home offline the API returns 409 "<X> is offline".
4. **Alerts.** Set the ntfy topic on the server. The server alerts for every chat it sees,
   including PC chats it receives live; the PC sends alerts only while its link to the server is
   down (or when it has no server). One topic, one alert per event, nothing extra on the link.
5. **Old tasks get a zone.** When the PC pins its old tasks it stamps its own IANA zone
   (`iana-time-zone` crate) as `tz`, so moving them keeps their hour. Same on the server.
6. **Folder check only when the folder changes.** An update from the link whose `repo_path`
   differs from the stored one must pass the receiving machine's folder check; if it fails, the
   receiving machine keeps its own folder and takes the rest of the update. The home's folder
   value is the one that sticks (it re-sends after the merge).
7. **Phone scope.** A chat-scope phone may manage schedules: chats from the phone can already run
   in auto-edit, and tasks are capped the same way (auto-edit at most, folder inside the default
   folder when set over the link).
8. **`tz` is set** when a task is created or its timing text changes, never on other edits.

## Left to the builder

- Where the new kv keys and tombstones live, and the exact frame/merge code, following
  `peer.rs` and `sync.rs` patterns.
- The time-zone crate (`chrono-tz` is the expected choice).
- Phone screen layout, following the existing sheet and list styles.
- Desktop: show the "runs on" pill and a move action in the existing schedule panel.

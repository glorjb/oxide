# Changes

## 1.0.0

The first release meant for everyone.

**New**

- A new interface: one calm window instead of three crowded columns and two modes. Everything that was there before is still there, and Ctrl+K finds all of it.
- One program file. The interface is compiled in, so `oxide.exe` runs from any folder.
- An installer that does not need an administrator, and a portable zip.
- Claude Code's five-hour and weekly limits are read automatically, like Codex's.
- Files open beside the chat: web pages, documents, spreadsheets, PDFs, images and Mermaid diagrams.
- Temper, a new default theme. The earlier themes are still in Settings, Appearance.

**Fixed**

- "Ask first" now works with Claude Code: its questions appear in the chat to allow or deny. Before, it silently refused.
- "Ask first" now holds OpenCode back; it used to run everything. Gemini follows the chosen permission too, and your own agent settings can no longer loosen it.
- "Allow for this chat" is remembered. It used to count only once.
- Agents may work for as long as they need. They used to be cut off after three minutes.
- Stop also ends programs that an agent started.
- When an agent fails, you see its own explanation.
- Oxide opens about two seconds sooner.
- Stopping a chat now also closes the question it was waiting on.
- A chat that was waiting for approval when Oxide closed no longer stays stuck.
- Allowing one step no longer marks the whole chat as finished.
- Starting a helper program no longer opens a black console window.
- Oxide no longer shows thinking steps that the agent did not report.

# MCP server: Claude and other AI assistants

NotepadEX has a built-in [Model Context Protocol](https://modelcontextprotocol.io) server, so that Claude (Claude Code, Claude Desktop) and other AI assistants that speak MCP can work with the documents open in the editor: the text as it is on screen, unsaved changes included.

Passwords and keys that NotepadEX finds in a document are given as placeholders like `<HIDDEN_SECRET_1a2b3c4d>`. An edit made with these tools turns a placeholder back into the secret; one the assistant writes to the file itself would not be. **Hide passwords and keys in the text that models get** in the Agent Panel's Settings turns this off. See [AGENT.md](AGENT.md).

It is **off by default**. Nothing listens until it is turned on in **Settings > Preferences > MCP Server**:

| Control | What it does |
|---|---|
| Enable the MCP server for Claude and other AI assistants | Starts the server; unchecked, it stops at once |
| Port | Where it listens: `http://127.0.0.1:<port>/mcp` (default 39217) |
| Allow changes to documents (edit, save, run commands) | Unchecked, the assistant can only read, search and open documents |
| Copy Claude Code Command | Copies the `claude mcp add` command below |
| Copy Claude Desktop Config | Copies the `mcpServers` entry below, with the path of this `notepadex` program |
| New Key | Makes another key; what has the old one is refused from then on |

The server listens on 127.0.0.1 only and refuses requests whose `Host` or `Origin` is not this computer, so other machines and web pages cannot reach it. With several NotepadEX windows open, the first one that starts the server answers; the others show "Cannot listen on port" on the page.

## The key

Every request must carry the server's key, as `Authorization: Bearer <key>`; without it the answer is 401. Else any program on the computer could read the open documents. The setups copied from **MCP Server** and **Integrations** have the key in them. Setups made with version 0.6.7 or earlier have none and must be copied again; NotepadEX says so once in the status bar when it refuses a program.

The key is made when it is first needed and kept in the system's credential store. Without one it is in `keys/mcp-key` in the settings folder, readable by the user alone. `notepadex --mcp-stdio` takes the key from the environment variable `NOTEPADEX_MCP_KEY` and never looks it up by itself, because any program can start it.

This does not stop a program that runs as the user and reads the assistant's own settings file or the credential store.

## Claude Code

Claude Code connects to the server's address (HTTP transport):

```sh
claude mcp add --transport http notepadex http://127.0.0.1:39217/mcp --header "Authorization: Bearer <key>"
```

Add `--scope user` to have it in every project. `/mcp` in Claude Code shows whether it is connected.

## Claude Desktop

Claude Desktop starts its local servers as programs. `notepadex --mcp-stdio` is that program: it passes the messages from its standard input to the running NotepadEX and its answers back, and starts NotepadEX when it is not running. In Claude Desktop, **Settings > Developer > Edit Config** opens `claude_desktop_config.json`; add NotepadEX under `mcpServers` and restart Claude:

```json
{
  "mcpServers": {
    "notepadex": {
      "command": "C:\\Program Files\\NotepadEX\\notepadex.exe",
      "args": ["--mcp-stdio"],
      "env": { "NOTEPADEX_MCP_KEY": "<key>" }
    }
  }
}
```

On macOS the command is `/Applications/NotepadEX.app/Contents/MacOS/notepadex`; on Linux, the path of `notepadex`. The **Copy Claude Desktop Config** button fills in the right path and the key.

Other clients connect the same way: by HTTP to `http://127.0.0.1:<port>/mcp`, or by starting `notepadex --mcp-stdio`, with the key.

## Tools

Documents are named by the `id` from `list_documents`, their full path or their tab name; without one a tool works on the active document. Lines and columns count from 1.

| Tool | What it does | Needs "Allow changes" |
|---|---|---|
| `list_documents` | The open tabs: id, name, path, language, unsaved changes, active | |
| `read_document` | The text, or lines `start_line..=end_line`, optionally numbered | |
| `get_selection` | The caret and the selected text of every selection | |
| `search` | Matches in all open documents or one: text, regex, match case, whole word | |
| `open_file` | Opens a file (or switches to it) | |
| `new_document` | A new untitled document, optionally with text | |
| `create_file` | Creates a file with text and opens it; an existing file is replaced only with `overwrite` | yes |
| `activate_document` | Switches to a tab | |
| `select_range` | Selects a range and scrolls to it, to show the user a place | |
| `close_document` | Closes a tab; with unsaved changes NotepadEX asks the user | |
| `list_commands` | The menu commands, such as `IDM_EDIT_UPPERCASE`, with their titles | |
| `replace_text` | Replaces an exact piece of text (once, or everywhere with `replace_all`) | yes |
| `insert_text` | Inserts at the caret or at a line and column | yes |
| `replace_selection` | Replaces the selected text | yes |
| `set_document_text` | Replaces the whole text | yes |
| `save_document` | Saves, or saves as a path | yes |
| `run_command` | Runs a menu command on the active document | yes |

Every tool also states, in its MCP annotations (`readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`), whether it only reads, may replace something, can be repeated without further effect, and reaches beyond the editor, so that the assistant can warn you before a call.

The MCP server needs no tokens, and reads none from the environment. The GitHub token in Preferences > Integrations is only for the releases that extensions look up, and is kept encrypted.

Every edit is one undo step in the editor (Ctrl+Z takes it back) and is not saved until `save_document` or the user saves.

## How it works

`crates/notepadex/src/mcp/`:

- `http.rs`: the Streamable HTTP transport (POST with JSON-RPC, JSON answers; no event stream, which MCP allows for a server that never calls the client).
- `key.rs`: the key.
- `protocol.rs`: `initialize`, `ping`, `tools/list` and `tools/call`. A tool call is queued for the window and waited for (20 seconds at most).
- `tools.rs`: the tools, run by the window between two frames, so they see and change the documents exactly as the user does.
- `bridge.rs`: `--mcp-stdio`.
- `mod.rs`: the Preferences page, and starting and stopping the server as it changes.

The page is NotepadEX's own (Notepad++ has none like it). Its template is in `resources.rs` in the resource script form of Notepad++'s `preference.rc`, at the size and position of the other pages, and its values are kept in `config.xml` like every other page's.

# Agent Panel and Inline Assist (Ollama)

NotepadEX has Zed's agent panel and inline assistant, set up for [Ollama](https://ollama.com) alone. Every model comes from your own Ollama server, on this computer or another one you choose. Nothing is sent anywhere else. Both are part of the desktop app; the web app cannot reach an Ollama server.

## Setting up

1. Install Ollama from [ollama.com/download](https://ollama.com/download) and start it (`ollama serve`, or the Ollama app).
2. Pull a model. Models that can use tools work best in the agent panel, for example `ollama pull qwen3` or `ollama pull llama3.1`.
3. In NotepadEX, open **View > Agent Panel**. It finds Ollama at `http://127.0.0.1:11434` (or `OLLAMA_HOST`), and lists every local model with its size, context window and capabilities (tools, thinking, vision).

Another server goes in the panel's **Settings > API URL**, for example `192.168.1.20` or `https://ollama.example.com`.

## Agent Panel

The agent works in the project: the folders of **Folder as Workspace**, or, without them, the folders of the open files. It also works on the open documents, untitled ones included.

It has Zed's file tools: `read_file`, `write_file` (creates or overwrites a file), `edit_file`, `list_directory`, `find_path`, `grep`, `create_directory`, `copy_path`, `move_path` and `delete_path` (to the Recycle Bin). It also has the editor tools of the MCP server: `list_documents`, `read_document`, `get_selection`, `search`, `replace_text`, `insert_text`, `replace_selection`, `set_document_text`, `create_file` (a new untitled tab, or a file on disk), `open_file` and `save_document`.

A tool that changes something waits on a card that shows the change: the new file, or a diff. **Allow** runs it once. **Always Allow** runs that tool without asking from then on (Settings lists those tools and can take them back). **Deny** tells the model it was refused. Created and edited files open in tabs.

The profile next to the model chooses the tools, as in Zed:

| Profile | Tools |
| --- | --- |
| Write | All of them |
| Ask | Only the ones that read and search |
| Minimal | None: a plain chat |

Answers stream in. A model that can think shows its thought process, folded, above the answer (Settings can turn thinking off). A model without tool support still answers, and each code block of an answer has **New File**, **Insert** and **Copy** buttons. **New Thread** starts over, and **History** goes back to the earlier threads of the session.

Settings also has the **context window**, the most context asked of a model (`num_ctx`, 16,384 tokens by default). A larger window needs more memory.

## Inline Assist

Select text, or put the caret where new text should go, then press **Ctrl+Shift+I** (or **Edit > Inline Assist...**). Type what you want and press Enter. The model gets the document around the selection with Zed's prompt, and its rewrite shows as a diff. **Accept** (Ctrl+Enter) replaces the selection as one undo step, **Reject** (Esc) leaves it, and **Regenerate** asks again. The Shortcut Mapper can give Inline Assist another key; Zed's Ctrl+Enter is Notepad++'s word completion.

The settings are kept in `agent.json` in the NotepadEX settings folder.

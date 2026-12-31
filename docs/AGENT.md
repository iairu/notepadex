# Agent Panel and Inline Assist

NotepadEX has Zed's agent panel and inline assistant. Models come from your own [Ollama](https://ollama.com) server, on this computer or another one you choose, and, with your own API keys, from Anthropic (Claude), OpenAI and OpenRouter. Nothing is sent to a hosted provider unless you add its key and choose one of its models. Both also work in the web app, where API keys and threads are kept in the browser; external agents, MCP servers and copies of the project need the desktop app.

## Setting up Ollama

1. Install Ollama from [ollama.com/download](https://ollama.com/download) and start it (`ollama serve`, or the Ollama app).
2. Pull a model. Models that can use tools work best in the agent panel, for example `ollama pull qwen3` or `ollama pull llama3.1`.
3. In NotepadEX, open **View > Agent Panel**. It finds Ollama at `http://127.0.0.1:11434` (or `OLLAMA_HOST`), and lists every local model with its size, context window and capabilities (tools, thinking, vision).

Another server goes in the panel's **Settings > API URL**, for example `192.168.1.20` or `https://ollama.example.com`.

## Hosted models: Claude, OpenAI and OpenRouter

Open the Agent Panel's **⚙ Settings**, and under **Hosted models** paste a key and press **Save**:

| Provider | Get a key | Environment variable |
| --- | --- | --- |
| Anthropic (Claude) | [platform.claude.com/settings/keys](https://platform.claude.com/settings/keys) | `ANTHROPIC_API_KEY` |
| OpenAI | [platform.openai.com/api-keys](https://platform.openai.com/api-keys) | `OPENAI_API_KEY` |
| OpenRouter | [openrouter.ai/settings/keys](https://openrouter.ai/settings/keys) | `OPENROUTER_API_KEY` |

Keys are kept in the system's credential store, never in the settings files: the Windows Credential Manager (as `NotepadEX/anthropic-api-key` and so on), the macOS Keychain, or the Secret Service on Linux (GNOME Keyring, KWallet, through `secret-tool`). On a Linux system without one they go to `apiKeys.json` in the settings folder, readable only by you. A Linux keyring that is locked has 25 seconds to be unlocked; after that NotepadEX goes on without it until the next start, and says so in the settings. Without a saved key, the provider's environment variable is used. **Remove** deletes a saved key. Preferences > AI Agent > Unsafe Options can keep the keys as plain text in `apiKeys.json` instead, once its sentence is typed.

The web app encrypts each key with AES-256-GCM before it goes into the browser's `localStorage`. The browser holds the encryption key in IndexedDB and never shows it, not even to the page. This hides your keys from anyone who copies the page's storage, but not from a script running in the page or from someone using your browser profile. So don't save a key on a shared computer. A browser that can't encrypt, for example on a page without `https`, keeps a key only until you close the page. Keys saved as plain text by an earlier version are encrypted at the next start.

The model picker then lists the provider's models under its name, beside Ollama's. With a Claude key and no model chosen yet, the panel picks Claude Opus 5.5.

- **Claude** is reached with the official Anthropic SDK. Models that can think use adaptive thinking, and its summary shows above the answer; with **Let models think** off, thinking is turned off where the model allows it, else the model is asked for low effort. Thinking blocks go back to Claude unchanged on the next turn. Claude Fable 5.x, Opus 5.x and Sonnet 5.5 ask with Anthropic's server-side refusal fallback (`fallbacks: "default"`): a request one model declines is answered by another, and only that answer is kept.
- **OpenAI** lists its chat models (GPT and the o-series) and uses the Chat Completions API.
- **OpenRouter** lists every model it offers, marked with tools, thinking and vision as OpenRouter reports them. A model without tools only chats, as an Ollama model without tools does.

Hosted models are billed by their provider. The context window setting is Ollama's alone; hosted models use their own.

## When a model cannot be used

NotepadEX looks whether a model or an agent works when you pick it in the panel's list. If it doesn't, the thread says why, with **Check Again**: the server cannot be reached, the model is not installed in Ollama (with the command that installs it), the API key was refused, or the agent's program is missing, ended, or wants you to sign in. A message to it is answered with the reason too. A model that is gone stays picked until you choose another one: NotepadEX does not change to another model by itself.

## Agent Panel

The agent works in the project: the folders of **Folder as Workspace**, or, without them, the folders of the open files. It also works on the open documents, untitled ones included.

**The document in front of you** is the one that "summarize the document" or "fix this file" means: the tab last active in the editor, untitled and unsaved ones included. Every message tells the model which one it is. A model with tools then reads it when the message is about it. A model without tools, or in the Minimal profile, gets its text with the message (a long one with its middle left out, and only again when it has changed). An external agent gets the path, and the text too when the document has unsaved changes, has no file or is outside the first project folder. The text of a file that may hold passwords or keys (below) is not sent this way, and secrets inside other documents are hidden in it, for external agents too.

It has Zed's file tools: `read_file`, `write_file` (creates or overwrites a file), `edit_file`, `list_directory`, `find_path`, `grep`, `create_directory`, `copy_path`, `move_path` and `delete_path` (to the Recycle Bin). It also has the editor tools of the MCP server: `list_documents`, `read_document`, `get_selection`, `search`, `replace_text`, `insert_text`, `replace_selection`, `set_document_text`, `create_file` (a new untitled tab, or a file on disk), `open_file` and `save_document`.

When a folder of the project is indexed for **Search > Search by Meaning**, the agent also has `semantic_search`: it finds passages by what they say. The search runs with the embedding model chosen there; the passages found go to the model of the chat, as the files it reads do. The ☰ menu of that panel can take the tool away.

A tool that changes something waits on a card that shows the change: the new file, or a diff. **Allow** runs it once. **Always Allow** runs that tool without asking from then on (Settings lists those tools and can take them back). **Deny** tells the model it was refused. Created and edited files open in tabs.

What a tool reads goes to the model, so these wait for **Allow** too, in every profile and even for tools on the Always Allow list:

- A file or folder outside the project that is not open in a tab. Links and `..` are followed first, and the card shows where the path really leads. A path on another computer (`\\server\share`) is not even looked at before you allow it.
- A file that may hold passwords or keys, by its name: `.env` (not `.env.example`), `*.pem`, `*.key`, `id_rsa`, `credentials.json`, `secrets.yml`, `.npmrc`, `.git/config`, everything in `.ssh`, `.aws` and the like. The list is in `crates/notepadex/src/agent/reach.rs`. `grep` and `search` leave these files out and tell the model so.

**Allow in This Thread** allows that file for the rest of the thread, until NotepadEX closes. A file the agent was allowed to open from elsewhere does not bring its folder into the project. Without a workspace, a file directly in the home folder or at the top of a drive does not make that whole folder the project. A rules file that is a link out of its project folder is not read.

**Secrets inside ordinary files** are hidden. Passwords, tokens and private keys that NotepadEX finds in the text (by the form of well-known keys, by names such as `password` or `API_KEY`, and in addresses such as `postgres://user:password@host`) go to the model as a placeholder like `<HIDDEN_SECRET_1a2b3c4d>`. That covers what the tools read, your messages, the rules files, Inline Assist and the completions as you type, with local models too. When the agent edits the file, the placeholder becomes the secret again. It works only in the file the secret is in; anywhere else the change fails and nothing is written. A file with secrets in its name that you allowed is shown as it is.

Not every secret can be recognised, and now and then something harmless is hidden. **Hide passwords and keys in the text that models get** in the panel's Settings turns it off (`hideSecrets` in `agent.json`). The rules are in `crates/nex-core/src/leaks.rs`.

External agents and MCP servers are programs of their own and do not ask; [what they may open](#what-programs-may-open) is limited in another way. Nothing is hidden from external agents in the files they read.

The profile next to the model chooses the tools, as in Zed:

| Profile | Tools |
| --- | --- |
| Write | All of them |
| Ask | Only the ones that read and search |
| Minimal | None: a plain chat |

Answers stream in. A model that can think shows its thought process, folded, above the answer (Settings can turn thinking off). A model without tool support still answers, and each code block of an answer has **New File**, **Insert** and **Copy** buttons. **New Thread** starts another one, and **History** goes back to the earlier threads.

**Up** on the first line of the message box shows the message you sent before, and the ones before that, in this thread and then in the earlier ones. **Down** goes through the lines of the message to its end, and from there to the next message, up to what you were typing. A message you change on the way stays changed until you send one.

Settings also has the **context window**, the most context an Ollama model is asked for (`num_ctx`, 16,384 tokens by default). A larger window needs more memory.

## Long jobs

- **Pauses.** A job runs for up to 200 tool rounds, then waits for **Continue** (Settings > **Pause a job after**). It also pauses when the agent makes the same tool calls with the same results five times in a row. **Continue** also goes on after Stop, an error, or a restart.
- **Condensing.** When a conversation takes three quarters of the model's context window, the model first writes a summary of its older part, and goes on with the summary and the recent messages. The thread shows where that happened, with the summary folded, and keeps every message. **Condense**, beside the token count, does it at once. A provider that refuses a conversation as too long is asked again after condensing.
- **Long results.** The results of one round take at most about a third of the window; the middle of a longer one is left out, and the model is told so.
- **After closing.** The latest 100 threads are kept in `agentThreads` in the settings folder, on this computer only (Cloud Sync leaves them out). They include what the agent read from your files. **✕** in History deletes a thread, and Settings can turn keeping them off. A tool call that waited or ran when NotepadEX closed is marked as interrupted. **Restore Checkpoint** is there only for messages sent since NotepadEX started. An external agent opens its earlier session again if it can; if not, the thread says that it does not remember the conversation.

## Several jobs at once

**New Thread** no longer stops the thread before it: every thread goes on with its job while you work in another one. A list at the top of the panel shows the threads that work, need your answer, or have changes to review; click one to go to it. The status bar says when a thread you are not looking at needs you or is done. Each thread keeps its own model and profile. How many answers an Ollama server gives at the same time is its own setting (`OLLAMA_NUM_PARALLEL`).

A new thread has a choice under the message box:

- **In the project**: the agent works in your files, and each change waits for Allow.
- **In its own copy**: the agent works in a copy of the project, without asking for each change, and you review all its changes at the end. This is what a thread gets by itself when it is started while another one works. **Settings > Start every thread in its own copy of the project** makes it the choice for all.

The copy is a git worktree of each repository of the project, in `agentCopies` (in `%LOCALAPPDATA%\NotepadEX` on Windows, else in the settings folder of this computer). It starts as your project is at that moment: uncommitted changes, new files and the unsaved text of open documents included. What git ignores (build output, `node_modules`, `.env`) is not in it, nor new files over 50 MB. Your branches, index and files are left alone. The copy needs a repository on this computer with at least one commit; folders on servers and in WSL are worked in directly, and so are folders of the project that are not in git, where each change asks as before.

When the job is done, **Review the agent's changes** lists the files with their diffs:

- **Apply to Project** merges the checked files into the project, and into open documents with unsaved changes without saving them. Where you changed the same lines meanwhile, the file gets conflict markers, with the editor's Accept buttons. A file that cannot be merged is left alone and stays in the review.
- **Discard** drops the changes.
- **Undo** takes back the last Apply or Discard, until the thread's next message.

Nothing is committed: the changes are yours to commit. Changes not reviewed yet are still there after a restart, and a thread that has some cannot be deleted. When nothing is left to review, the thread's next message starts from the project as it is then.

In its copy the built-in agent has the file tools only: it can read the open documents, but not change them. MCP tools still ask, and so does any change outside the copy. External agents run in the copy too; their edits inside it are allowed by themselves, and commands and everything else ask as the agent words it.

## External agents: Claude Code, Gemini CLI, Codex

The top of the model list has **External Agents**: programs that speak the [Agent Client Protocol](https://agentclientprotocol.com), as in Zed. Each runs with its own models, sign-in and billing, and works in the first project folder.

| Agent | Command |
| --- | --- |
| Claude Code | `npx -y @agentclientprotocol/claude-agent-acp` (needs Node.js 22) |
| Gemini CLI | `gemini --acp` (`npm install -g @google/gemini-cli`) |
| Codex | `npx -y @zed-industries/codex-acp` (needs Node.js) |
| OpenCode | `opencode acp` ([opencode.ai](https://opencode.ai)) |

The first time an agent of `npx` is picked, npm downloads it. The panel says **Installing Claude Code agent…** until that is done, and **Checking Claude Code…** while an installed one starts.

**Settings > External agents** adds any other ACP agent by a name and a command line (for example `goose acp` or `opencode-ai acp`). On Windows an agent can run inside WSL: give it a command line that starts with `wsl`, such as `wsl -d Ubuntu -- gemini --acp`. It then gets paths as WSL has them (`/mnt/c/...`, `/home/...`), and those it sends back are translated. When NotepadEX was started by its installer, it starts itself once more through Explorer: what Windows Installer starts does not follow the folder links of Scoop and nvm, and `npx` or `opencode` would not be found behind them. A thread keeps the agent it started with; picking another agent starts a new thread on the next message.

**Where programs are found.** On macOS and Linux, NotepadEX looks for agents, language servers, formatters and other programs in the `PATH` that a new terminal has, with what your `.zshrc` or `.bashrc` adds. It asks your shell once a start, in the background, and keeps the answer for the next start, so a program you just installed may need NotepadEX to start again. The shell gets the variable `NOTEPADEX_RESOLVING_ENVIRONMENT=1`, for a `.zshrc` that wants to skip something slow. Started from a terminal, NotepadEX uses that terminal's `PATH`.

**The agent's own models.** The list beside the agent has the models that the agent offers, for example those of your Claude subscription. NotepadEX gets them from the agent, which starts when you pick it. The model you choose is used in the thread shown, from its next message on, and in new threads. An agent that offers no list uses the model in its own settings.

The panel shows the agent's answers, its thought process, its plan (with what is done), and a card for each tool call, with the diff of an edit. When the agent asks permission, its own options are the buttons (**Allow**, **Always Allow**, **Reject**…). The agent reads files through NotepadEX, so it sees the unsaved text of open documents, and the files it writes are updated in their tabs. When the agent asks you to sign in, its sign-in methods are buttons: Claude Code's **Log in with Claude** opens the login in a terminal; press **Retry** when done. **Stop** cancels the turn.

## MCP servers

**Settings > MCP servers** adds Model Context Protocol servers (Zed's context servers) by a name, a command line and, if needed, environment variables, for example `github` with `npx -y @modelcontextprotocol/server-github` and `GITHUB_PERSONAL_ACCESS_TOKEN=…`. The variables, and arguments that look like a key (`--api-key …`, `TOKEN=…`), are [stored encrypted](SETTINGS.md#passwords-and-keys), not in `agent.json`. Each server runs while it is checked; the list shows how many tools it offers (hover for their names), and **Restart** starts a failed one again.

Their tools join the built-in agent's own, named `mcp__server__tool`. A tool the server marks read-only runs at once; any other asks for **Allow** first, and the Ask profile leaves it out. The servers are also handed to external agents when their sessions start.

## What programs may open

External agents, MCP servers and [language servers](LANGUAGE_SERVERS.md) run in a fence that the operating system keeps, for them and for everything they start. On Linux and macOS it is on from the start. On Windows it is on from the start for the language servers that are known to work with it; the others and all agents and MCP servers follow after **Set Up** in File > Program Access, which needs an administrator once ([more below](#windows-without-an-administrator)). They open:

- the project: its folders, the repository around them (read only, except `.git` for agents) and the agent's copies of it
- their own files, such as `~/.claude` for Claude Code, and for other programs the folders named like them (`~/.goose`, `~/.config/goose`)
- the system, and the tools and caches in the home folder (`~/.cargo/registry`, `~/.npm`, `~/.nvm` and so on; the list is in `crates/nex-fence/src/places.rs`)
- files and folders named in the command line or the variables of an agent or MCP server you added, so `npx -y @modelcontextprotocol/server-filesystem ~/notes` still works with the full path
- temporary files

The rest of the home folder is closed: documents, other projects, `~/.ssh`, passwords of other tools, browsers. Other users' folders and other drives are closed too.

**File > Program Access** changes this. It turns the fence off for a kind of program or for one program, and opens more folders to all of them, for reading or for changing too. A project that uses a library in a folder beside it needs that folder there. Programs start again when something changes. The choices are in `fence.json` in this computer's settings folder and are not synced.

How the system keeps the fence:

- **Linux:** Landlock, from Linux 5.13 on. Without it programs run as before, and the window says so.
- **macOS:** a sandbox profile for `sandbox-exec`.
- **Windows:** a Windows user that the programs run as, `NotepadEX-` and eight letters or digits. **Set Up** adds the user (hidden on the sign-in screen, with a random password that is kept encrypted for you) and 41 groups for the folders it may open, of which each program gets only its own (and one more, with a rule of the Windows Firewall, for [sites](#where-programs-may-connect)). **Remove** deletes them. Each folder that is opened gets entries in its permissions. For a large folder that takes a while the first time, and Remove takes them out again. Differences to the other systems:
  - Folders outside your user folder that every user of the computer may read, such as most on a second drive, can still be read. They cannot be changed.
  - Programs from the Microsoft Store (Python, for one) cannot run as another user. Install them from their own website, or let the program that needs them out.
  - Passwords in the Windows Credential Manager are yours alone, so a sign-in that is kept there does not work.
  - A repository that an agent creates belongs to the other user, and git asks you to trust it (`safe.directory`).
  - Files that you move into the project from elsewhere keep their old permissions. Copy them instead if a program cannot open them.

#### Windows without an administrator

Without **Set Up**, a limited program runs as your own Windows user with a restricted token: it opens a file only when the file's permissions name the program too, or everybody. NotepadEX adds that entry to the project and to the program's own folders the first time, and **Set Up** takes it out again. Windows keeps the limit for everything the program starts.

It is on for the language servers in `WITHOUT_ACCOUNT` of `crates/nex-fence/src/lib.rs`, which passed the checks of `cargo run -p nex-lsp --example check -- --limits` inside it. These are 31, among them clangd, jdtls, Ruff, pylsp, Intelephense and those for HTML, CSS, JSON and YAML, but not Pyright, rust-analyzer, gopls and the TypeScript server. Any other program can be ticked in File > Program Access to try it. What does not work there:

- A Node.js program that starts another program and reads what it writes: agents that run commands, Gemini CLI, the TypeScript server, and Pyright when it asks Python where its packages are. The pipes that Node.js makes are open only to your whole account.
- Git Bash and other MSYS2 or Cygwin programs. Git itself, PowerShell and the Command Prompt work.
- Programs that use the encryption of Windows for HTTPS (Schannel), such as cargo when it downloads crates, and .NET. Git is told to use OpenSSL.
- [Limits to sites](#where-programs-may-connect), limits for Notepad++ plugins, and [Restricted Mode](TESTS.md#restricted-mode). They need **Set Up**.

This closes files. A program that means harm still runs on your desktop as you, and may find a way around it, such as reading what other programs hold in memory. Open code that you do not trust in [Restricted Mode](TESTS.md#restricted-mode), after **Set Up**.

#### On servers

Agents and language servers that run on an SSH server, in WSL or in a dev container are limited there too, with the same choices, from the start. This needs Linux 5.13 or later on an x64 or ARM64 processor: the small program that keeps the limits for [Restricted Mode](TESTS.md#restricted-mode) is copied to `~/.local/share/notepadex/fence` on the server. On another server they run without limits, unless you limited the program to some sites; then it does not start. An agent or MCP server you added with a command line that starts with `wsl` is limited in the distro.

#### What it does not do

- It is about files. The programs connect to any site unless you [limit them to some](#where-programs-may-connect).
- What a program writes into the project can run later, outside the fence: a script, a git hook, a task.
- An agent cannot use your SSH keys, so `git push` over SSH fails inside it. Push from NotepadEX or a terminal.
- Codex has a sandbox of its own for the commands it runs, which may not start inside another one. If its commands fail, let Codex out in File > Program Access; its own sandbox then still applies.
- An agent's sign-in in a terminal runs outside the fence. If another sign-in cannot open the browser, sign in with the agent's own command in a terminal.
- Terminals, notebooks, tasks, tests, formatters and the debugger have a fence of their own, [Restricted Mode](TESTS.md#restricted-mode). It also holds on servers, in WSL and in dev containers.

### Notepad++ plugins

On Windows the fence also holds Notepad++ plugins that run in a process of their own. It is off for the plugins that were there when limits came, and for those first loaded before **Set Up** was pressed. A plugin that is new after that is limited, unless `NEEDS_MORE` in `crates/notepadex/src/npp/limit.rs` names it. The names of the plugins met so far are in `plugins/.notepadex-met` of this computer's settings folder. Tick or clear a plugin's box in File > Program Access and start NotepadEX again.

A limited plugin opens:

- the folders of the workspace, as they were when NotepadEX started (for changing too)
- the `plugins` folder (read only) and its `Config` folder, which all plugins share
- NotepadEX's program folder, the system, temporary files and the folders allowed in Program Access

It gets no keys or passwords from the environment. NotepadEX opens and saves files for plugins (`NPPM_DOOPEN`, `NPPM_LOADSESSION`, `NPPM_SAVECURRENTFILEAS` and the session messages), so for a limited one it asks you first when the file is outside of these folders and not open already.

With **Only these sites**, the proxy described below is also given to WinINet, through a small proxy in the plugin's process that adds the password. Plugins with libcurl use the variables. Others, WinHTTP among them, cannot connect.

What it does not do: a plugin runs on your desktop, has the text of every open document, and can send keys and menu commands to NotepadEX. So the fence is no wall for one that is made to do harm. While NotepadEX runs as administrator a limited plugin does not start, because Windows keeps windows of programs with fewer rights apart. Other plugins run as before.

## Where programs may connect

In File > Program Access, each program has a list beside it: **Any site**, or **Only these sites** with one site on each line:

| Written | Allows |
|---|---|
| `api.example.com` | this name |
| `*.example.com` | `example.com` and every name that ends in `.example.com` |
| `example.com:8080` | this port only |
| `localhost:3000` | what listens on this port of your computer |

When you choose **Only these sites**, the list starts with the sites the program has connected to so far. An empty list allows none. The program starts again when you turn the limit on or off; a change to the list counts for its next connection, and one that is open already stays open.

When a limited program asks for another site, it is blocked and NotepadEX offers to allow that site.

**File > Program Connections** is the log: which program, or code of a project in Restricted Mode, connected to which site, how often, when, how much it sent and received, and what was blocked. It has the names of sites and their ports, not the addresses of pages and not what was sent. It is `connections.jsonl` in this computer's settings folder (about 2 MB at most, then the oldest go) and is not synced. **Clear Log** deletes it, and "Keep a log of connections" in Program Access turns it off for programs that may connect to any site.

How it works: NotepadEX is a proxy for these programs, on this computer only, with a password for each of them. They learn of it from the usual variables (`HTTPS_PROXY`, `HTTP_PROXY`, `NODE_USE_ENV_PROXY`). Encrypted connections stay encrypted; NotepadEX sees the name of the site. When NotepadEX itself was started with `HTTPS_PROXY` or `HTTP_PROXY`, it connects through that proxy. (A SOCKS proxy is left to the programs. They cannot be limited then.) For a limited program the system closes every other way:

- **Linux:** a network of its own, in which only the proxy is. Where programs may not have one, as on Ubuntu since 23.10, Landlock (from Linux 6.7 on) and a filter for system calls. Landlock knows ports, not addresses: a program made to get around it could still reach a server elsewhere that listens on the port the proxy happens to have.
- **macOS:** the sandbox profile.
- **Windows:** a rule of the Windows Firewall, which has to be turned on. If you set up Program Access with an earlier version, press **Set Up Sites** there once. A limited program can still connect to other programs on this computer, and Windows still looks up names for it.

If the system cannot do this, a limited program does not start.

What to know:

- A program that may connect to any site does not have to use the proxy, so the log may miss some of its connections. For a limited one it is complete, apart from the gaps named above.
- A limited program that does not know proxies cannot connect at all. Java programs are among them.
- A program that is let out of the fence may connect to any site, whatever its list says.
- An allowed site can pass on what it gets. Allow a site such as `github.com` only if you would let the program publish there.
- The limit is for connections a program makes, not for those it accepts, and not for what other programs do for it, such as Docker.

## Rules

The built-in agent follows rules in every thread, as in Zed:

- **Project rules**: the first of `.rules`, `.cursorrules`, `.windsurfrules`, `.clinerules`, `.github/copilot-instructions.md`, `AGENT.md`, `AGENTS.md`, `CLAUDE.md` or `GEMINI.md` at the top of each project folder. So the rules written for other agents work here too.
- **My rules**: `rules.md` in the settings folder, for every project. **Settings > Rules > Edit My Rules** opens it.

The rules in use show under the panel's toolbar; click one to open it. **Settings > Rules** can turn the project's rules files off. External agents read their own rules files (Claude Code its `CLAUDE.md`, Gemini CLI its `GEMINI.md`), so nothing is added for them.

## Checkpoints

Before the agent changes a file or a document, NotepadEX keeps what was there, in a checkpoint of the message that led to the change. Once something has changed, **Restore Checkpoint** shows under that message: it puts every file and document back as it was before the message (files the agent created are removed, deleted ones come back), undoing what the agent did since. For the built-in agent the thread also goes back to that message, with its text in the message box to edit and send again. An external agent keeps its own memory of the conversation, so tell it what was undone.

For external agents, the files of edit, delete and move tool calls are kept before they run, and every file written through NotepadEX.

## Inline Assist

Select text, or put the caret where new text should go, then press **Ctrl+Shift+I** (or **Edit > Inline Assist...**). Type what you want and press Enter. The model gets the document around the selection with Zed's prompt, and its rewrite shows in the document as it is written: the lines that would go on red, the new ones on green under them, with the changed words marked. Nothing is changed yet. **Accept** (Ctrl+Enter) replaces the selection as one undo step, **Reject** (Esc) leaves it, and **Regenerate** asks again. **Up** and **Down** go through what you asked before, since NotepadEX was started.

The prompt stays under the change, or at the edge of the window when the change is longer than that. **▲** and **▼** go from one changed place to the next. You can scroll and type elsewhere in the meantime; if you edit the selected text itself, the rewrite no longer fits and can't be accepted. In View > Compare and in right-to-left text, the diff is in the prompt's box instead.

The lists beside the prompt are those of the Agent Panel: every model, the external agents (desktop only), and the models of the agent picked. The choice is one for both, so changing it here changes it in the panel too. An external agent answers in a session of its own, which is not in History. It may read the project's files, but NotepadEX refuses what it asks permission for, does not write files for it, and has it use its read-only or asking mode when it has one. When it wants you to sign in, its sign-in methods are buttons under the prompt.

The program of an external agent (`npx`, `opencode` and so on) goes on running in the background after an answer, with a session opened ahead for the next one, also when you pick another agent or model in between. It ends once nothing has used it for 30 minutes. Each use of Inline Assist starts that time again, and a thread of the panel with an open session keeps its agent running. **Preferences > AI Agent > Keep running for** sets another time in minutes (`agent.keep_agent_minutes` in `settings.json`); 0 ends the program as soon as nothing uses it. An agent still starts again when you open a folder that the one running may not open (see File > Program Access).

The Shortcut Mapper can give Inline Assist another key; Zed's Ctrl+Enter is Notepad++'s word completion.

The settings are kept in `agent.json` in the NotepadEX settings folder (`externalAgents`, `contextServers`, `useRules`, `maxToolRounds`, `keepThreads`, `ownCopy` and `hideSecrets` among them).

## Completions as you type

Edit > AI Completion > Completions as You Type shows the model's guess for
what comes next in grey at the caret, a short pause after you stop typing.
It works on Windows, macOS, Linux and in the web app.

- **Tab** takes the whole completion, **Ctrl+Right** takes its next word,
  **Esc** drops it. Typing what it shows keeps the rest offered.
- **Alt+\\** (Suggest Completion) asks at once, also with the setting off.
- Completions are offered where the rest of the line is blank or only
  closing brackets and quotes.

### The next edit

Edit > AI Completion > Predict the Next Edit (on with the completions as you type) offers what the last edit leaves to change elsewhere: an old name still used, a new argument missing. The old text is on red, the new line in a green box.

- **Tab** goes to the edit, and on its line makes it as one undo step and offers the next one. **Esc** drops it.
- **Alt+F9** (Suggest Next Edit) asks at once. The completions as you type have to be on, since they keep the recent edits.
- The model gets the recent edits as diffs and writes a short excerpt of the file again with the change finished; what differs is offered. This needs a model that follows instructions: qwen2.5-coder:3b works well, base models that only fill in the middle do not. The settings can name another model for edits than for completions.
- Completions and edits also get related parts of the other open documents and of files in the same folder that the text names. Files that hold secrets by their name (`.env`, keys) and encrypted documents are left out, [secrets in other files](#agent-panel) are hidden, and hosted models get none of it unless the settings allow it.

Edit > AI Completion > AI Completion Settings chooses the server, the model
(empty: the Agent Panel's), the pause before asking and the most lines one
completion offers. The settings are kept in `aiCompletion.json`. The
model list also has the Agent Panel's hosted models (Claude,
OpenAI, OpenRouter); they get the document with the caret marked, like the
Ollama models that cannot fill in the middle, and answer more slowly than
a small local model.

Models that fill in the middle (Ollama's `insert` capability, for example
`qwen2.5-coder`, `codestral`, `starcoder2` or `deepseek-coder-v2`) get the
text before and after the caret and work best:

```
ollama pull qwen2.5-coder:1.5b
```

Other models get the document with the caret marked and are asked for the
missing text alone; they are slower.

### Built in, without Ollama

On the desktop, AI Completion Settings > **Built in, offline** completes with a model that runs inside NotepadEX. No model comes with the program and none is downloaded by itself: press **Download** beside one. After that it needs no internet, and the text stays on this computer.

| Model | Download | Memory | |
| --- | --- | --- | --- |
| Qwen2.5-Coder 0.5B | 874 MB | about 1 GB | quick, good for finishing a line |
| Qwen2.5-Coder 1.5B | 1.9 GB | about 2.2 GB | better code, two to three times slower |

- The models are Alibaba Cloud's, under the Apache 2.0 license, and come from huggingface.co in fixed versions. Each file is checked against its SHA-256 before it is used. A download that was stopped goes on where it was; **Delete** removes a model.
- They are in `ai-models` in the settings folder of this computer and are not synced. When the synced settings choose a model that another computer does not have, NotepadEX says so there and downloads nothing.
- The model runs on the processor alone. It gets the 1,000 to 2,000 characters before the caret and 400 after it, and nothing of other files. In the middle of the text it finishes the line; at the end of a block it writes up to the most lines you set. The first completion takes longer, since the model is loaded. After ten minutes without use its memory is given back.
- These models are too small to predict the next edit, and the Agent Panel and Inline Assist do not use them.

Search by Meaning has a built-in model too: IBM's Granite Embedding 97M (123 MB, many languages), which its panel offers to download.

The engine is `crates/nex-offline`.

**GitHub Copilot.** On the desktop, AI Completion Settings can take the
completions from GitHub Copilot instead of a model. **Install and Sign In**
downloads GitHub's own language server for editors
(`@github/copilot-language-server` on npm, about 150 MB, into `lsp-servers`
in the settings folder; one on `PATH` is used if there is one) and then
shows a code to enter on GitHub. The account needs a Copilot plan; there is
a free one. The keys, the pause and the most lines are the same. The
documents you complete in are sent to GitHub, which also hears which
completions were shown and taken; the server's telemetry setting is off.
Files that hold secrets by their name (`.env`, keys, passwords) and encrypted
documents are never sent, nor are documents in which NotepadEX finds a password
or key: Copilot needs the whole text, so nothing can be hidden in it. Copilot learns of your other open files and the
project's folders only when you tick **Let Copilot use other open files and
the project's folders**. For
Copilot on a GitHub Enterprise server, enter its address in the settings
window. NotepadEX looks for a newer language server once a day and uses it at
the next start. Predict the Next Edit works with Copilot too. The web app has
no Copilot.

**Web app.** The page talks to Ollama from your browser, so Ollama has to
allow the page's origin. Start it with
`OLLAMA_ORIGINS=https://www.notepadex.com ollama serve` (the settings
window shows the exact origin). Safari blocks pages on https from reaching
`http://127.0.0.1`; use Chrome, Edge or Firefox.

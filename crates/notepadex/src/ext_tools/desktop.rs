//! Runs slash commands and context servers of extensions, on threads of
//! their own.

use super::{Configuration, Kind, Running, Source};
use crate::ext_host::{self, ExtensionInfo};
use crate::palette::{SlashCompletion, SlashEntry};
use nex_ext::mcp::Item;
use nex_ext_host::mcp::McpClient;
use nex_ext_host::{LocalProject, SlashCommand};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

fn command_of(e: &SlashEntry) -> SlashCommand {
    SlashCommand {
        name: e.name.clone(),
        description: e.description.clone(),
        tooltip_text: e.description.clone(),
        requires_argument: e.requires_argument,
    }
}

/// Calls `work` on a thread, and `done` with what came of it.
fn later<T: 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
    done: impl FnOnce(Result<T, String>) + Send + 'static,
) {
    std::thread::spawn(move || done(work()));
}

/// The completions of the argument of a slash command.
pub fn complete(
    info: &ExtensionInfo,
    command: &SlashEntry,
    args: Vec<String>,
    done: impl FnOnce(Result<Vec<SlashCompletion>, String>) + Send + 'static,
) {
    let (info, command) = (info.clone(), command_of(command));
    let work = move || {
        let list = ext_host::load(&info)?.complete_slash_command_argument(command, args)?;
        let shown = list.into_iter().map(|c| SlashCompletion {
            label: c.label,
            new_text: c.new_text,
            run: c.run_command,
        });
        Ok(shown.collect())
    };
    later(work, done);
}

/// The output of a slash command.
pub fn slash(
    info: &ExtensionInfo,
    command: &SlashEntry,
    args: Vec<String>,
    root: Option<PathBuf>,
    done: impl FnOnce(Result<String, String>) + Send + 'static,
) {
    let (info, command) = (info.clone(), command_of(command));
    let work = move || {
        let root = root.map(|r| ext_host::worktree(&r));
        let out = ext_host::load(&info)?.run_slash_command(command, args, root)?;
        Ok(out.text)
    };
    later(work, done);
}

/// What the extension says about setting up its context server `id`.
pub fn configuration(
    info: &ExtensionInfo,
    id: &str,
    done: impl FnOnce(Result<Option<Configuration>, String>) + Send + 'static,
) {
    let (info, id) = (info.clone(), id.to_string());
    let work = move || {
        let project = Arc::new(LocalProject(vec![]));
        let said = ext_host::load(&info)?.context_server_configuration(&id, project)?;
        Ok(said.map(|c| Configuration {
            installation_instructions: c.installation_instructions,
            default_settings: c.default_settings,
        }))
    };
    later(work, done);
}

/// A running context server.
#[derive(Clone)]
pub struct Client(Arc<McpClient>);

impl Client {
    /// Calls a tool, fills in a prompt or reads a resource.
    pub fn ask(
        &self,
        kind: Kind,
        item: Item,
        args: Value,
        done: impl FnOnce(Result<String, String>) + Send + 'static,
    ) {
        let client = self.0.clone();
        let work = move || match kind {
            Kind::Tools => client.call_tool(&item.name, args),
            Kind::Prompts => client.get_prompt(&item.name, args),
            Kind::Resources => {
                client.read_resource(item.detail["uri"].as_str().unwrap_or_default())
            }
        };
        later(work, done);
    }
}

/// Starts context server `id` for the project in `cwd`.
pub fn start(
    id: &str,
    source: Source,
    cwd: Option<PathBuf>,
    done: impl FnOnce(Result<Running, String>) + Send + 'static,
) {
    let id = id.to_string();
    later(move || started(&id, source, cwd), done);
}

fn started(id: &str, source: Source, cwd: Option<PathBuf>) -> Result<Running, String> {
    let project = cwd.clone();
    let (program, args, env, dir) = match &source {
        Source::Extension(info) => {
            let ext = ext_host::load(info)?;
            let cmd = ext.context_server_command(id, Arc::new(LocalProject(vec![])))?;
            let program = ext_host::program(info, &cmd.command);
            let named = program.to_string_lossy();
            crate::ext_permissions::ask_run(info, &named, &cmd.args, &cmd.env, None)?;
            (
                program,
                cmd.args,
                cmd.env,
                Some(ext_host::host().work_dir(&info.id)),
            )
        }
        Source::Settings { program, args, env } => (
            nex_lsp::install::which(program, None, "").unwrap_or_else(|| PathBuf::from(program)),
            args.clone(),
            env.clone(),
            cwd,
        ),
    };
    let mut named = Vec::new();
    if matches!(source, Source::Settings { .. }) {
        named.extend(args.iter().cloned());
        named.extend(env.iter().map(|(_, v)| v.clone()));
    }
    let needs = nex_fence::Needs {
        write: project.into_iter().chain(dir.clone()).collect(),
        named,
        ..Default::default()
    };
    let cmd = nex_fence::command(nex_fence::Kind::Mcp, id, id, &program, &needs)?;
    let mut client = McpClient::start_with(cmd, &program, &args, &env, dir.as_deref())
        .map_err(|e| e + crate::fence::hint(nex_fence::Kind::Mcp, id))?;
    client.watch(id, dir.as_deref());
    let tools = client.tools().unwrap_or_default();
    let prompts = client.prompts().unwrap_or_default();
    let resources = client.resources().unwrap_or_default();
    Ok(Running {
        name: client.server_name(),
        client: Client(Arc::new(client)),
        tools,
        prompts,
        resources,
    })
}

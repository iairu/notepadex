//! The fixture extension: one of each kind of Wasm contribution.

use zed_extension_api::{self as zed, serde_json, settings::LspSettings};

struct Fixture;

impl zed::Extension for Fixture {
    fn new() -> Self {
        Fixture
    }

    fn language_server_command(
        &mut self,
        id: &zed::LanguageServerId,
        worktree: &zed::Worktree,
    ) -> zed::Result<zed::Command> {
        let settings = LspSettings::for_worktree(id.as_ref(), worktree)?;
        if let Some(path) = settings.binary.and_then(|b| b.path) {
            return Ok(zed::Command {
                command: path,
                args: vec!["--from-settings".into()],
                env: vec![],
            });
        }
        // a file of the worktree, and a file the extension writes
        let marker = worktree.read_text_file("marker.txt")?;
        std::fs::write("written.txt", "hello").map_err(|e| e.to_string())?;
        let (os, _) = zed::current_platform();
        Ok(zed::Command {
            command: format!("{}/fixture-server", worktree.root_path()),
            args: vec![marker.trim().to_string(), format!("{os:?}")],
            env: vec![("FIXTURE".into(), "1".into())],
        })
    }

    fn language_server_initialization_options(
        &mut self,
        _id: &zed::LanguageServerId,
        _worktree: &zed::Worktree,
    ) -> zed::Result<Option<serde_json::Value>> {
        Ok(Some(serde_json::json!({"fixture": true})))
    }

    fn language_server_workspace_configuration(
        &mut self,
        _id: &zed::LanguageServerId,
        _worktree: &zed::Worktree,
    ) -> zed::Result<Option<serde_json::Value>> {
        Ok(Some(serde_json::json!({"fixture": {"lint": true}})))
    }

    fn complete_slash_command_argument(
        &self,
        _command: zed::SlashCommand,
        args: Vec<String>,
    ) -> zed::Result<Vec<zed::SlashCommandArgumentCompletion>> {
        Ok(["alpha", "beta"]
            .iter()
            .filter(|w| w.starts_with(args.first().map(String::as_str).unwrap_or("")))
            .map(|w| zed::SlashCommandArgumentCompletion {
                label: w.to_string(),
                new_text: w.to_string(),
                run_command: true,
            })
            .collect())
    }

    fn run_slash_command(
        &self,
        command: zed::SlashCommand,
        args: Vec<String>,
        _worktree: Option<&zed::Worktree>,
    ) -> zed::Result<zed::SlashCommandOutput> {
        let text = format!("{}: {}", command.name, args.join(" "));
        Ok(zed::SlashCommandOutput {
            sections: vec![zed::SlashCommandOutputSection {
                range: (0..text.len()).into(),
                label: "echo".into(),
            }],
            text,
        })
    }

    fn context_server_command(
        &mut self,
        id: &zed::ContextServerId,
        _project: &zed::Project,
    ) -> zed::Result<zed::Command> {
        Ok(zed::Command {
            command: "fixture-mcp".into(),
            args: vec![id.as_ref().to_string()],
            env: vec![],
        })
    }

    fn get_dap_binary(
        &mut self,
        adapter_name: String,
        config: zed::DebugTaskDefinition,
        _user_provided_debug_adapter_path: Option<String>,
        worktree: &zed::Worktree,
    ) -> zed::Result<zed::DebugAdapterBinary, String> {
        Ok(zed::DebugAdapterBinary {
            command: Some("fixture-dap".into()),
            arguments: vec![adapter_name],
            envs: vec![],
            cwd: Some(worktree.root_path()),
            connection: None,
            request_args: zed::StartDebuggingRequestArguments {
                configuration: config.config,
                request: zed::StartDebuggingRequestArgumentsRequest::Launch,
            },
        })
    }

    fn dap_request_kind(
        &mut self,
        _adapter_name: String,
        _config: serde_json::Value,
    ) -> zed::Result<zed::StartDebuggingRequestArgumentsRequest, String> {
        Ok(zed::StartDebuggingRequestArgumentsRequest::Launch)
    }

    fn dap_config_to_scenario(
        &mut self,
        config: zed::DebugConfig,
    ) -> zed::Result<zed::DebugScenario, String> {
        let program = match config.request {
            zed::DebugRequest::Launch(l) => l.program,
            zed::DebugRequest::Attach(_) => return Err("attach is not supported".into()),
        };
        Ok(zed::DebugScenario {
            label: config.label,
            adapter: config.adapter,
            build: None,
            config: serde_json::json!({"program": program}).to_string(),
            tcp_connection: None,
        })
    }
}

zed::register_extension!(Fixture);

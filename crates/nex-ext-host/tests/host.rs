//! Runs the fixture extension (tests/fixture, built to tests/fixture.wasm
//! with zed_extension_api 0.7.0) through the host.

use nex_ext_host::*;
use std::path::Path;
use std::sync::Arc;

fn host(root: &Path, settings: Option<&str>) -> (ExtensionHost, Arc<WasmExtension>) {
    let ext_dir = root.join("ext");
    std::fs::create_dir_all(&ext_dir).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixture.wasm"),
        ext_dir.join("extension.wasm"),
    )
    .unwrap();
    let settings_file = settings.map(|s| {
        let f = root.join("settings.json");
        std::fs::write(&f, s).unwrap();
        f
    });
    let host = ExtensionHost::new(HostConfig {
        work_dir: root.join("work"),
        install_dir: root.join("lsp"),
        settings_file,
        server: None,
        on_status: Arc::new(|_, _| {}),
        ask: Arc::new(|_, _| Err("no".into())),
    });
    let ext = host
        .load(ExtensionInfo {
            id: "fixture".into(),
            name: "Fixture".into(),
            version: "0.1.0".into(),
            dir: ext_dir,
            exec: vec![],
        })
        .unwrap();
    (host, ext)
}

#[test]
fn language_servers_slash_commands_context_servers_and_debug_adapters() {
    let tmp = tempfile::tempdir().unwrap();
    let (host, ext) = host(tmp.path(), None);
    assert_eq!(ext.api_version, Version::new(0, 7, 0));

    let project = tmp.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("marker.txt"), "found\n").unwrap();
    let wt: Arc<dyn WorktreeDelegate> = Arc::new(LocalWorktree::new(&project));

    // language servers
    let cmd = ext
        .language_server_command("fixture-ls", "Fixture", wt.clone())
        .unwrap();
    assert!(cmd.command.ends_with("fixture-server"), "{cmd:?}");
    assert_eq!(cmd.args[0], "found");
    assert_eq!(cmd.env, vec![("FIXTURE".to_string(), "1".to_string())]);
    // the extension wrote into its own work folder
    assert_eq!(
        std::fs::read_to_string(host.work_dir("fixture").join("written.txt")).unwrap(),
        "hello"
    );
    let init = ext
        .language_server_initialization_options("fixture-ls", "Fixture", wt.clone())
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&init).unwrap()["fixture"],
        true
    );
    let config = ext
        .language_server_workspace_configuration("fixture-ls", wt.clone())
        .unwrap()
        .unwrap();
    assert!(config.contains("lint"));

    // slash commands
    let command = SlashCommand {
        name: "echo".into(),
        description: "Echo".into(),
        tooltip_text: "Echo".into(),
        requires_argument: true,
    };
    let out = ext
        .run_slash_command(
            command.clone(),
            vec!["a".into(), "b".into()],
            Some(wt.clone()),
        )
        .unwrap();
    assert_eq!(out.text, "echo: a b");
    assert_eq!(out.sections[0].label, "echo");
    let completions = ext
        .complete_slash_command_argument(command, vec!["al".into()])
        .unwrap();
    assert_eq!(completions.len(), 1);
    assert_eq!(completions[0].new_text, "alpha");

    // context servers
    let mcp = ext
        .context_server_command("fixture-mcp", Arc::new(LocalProject(vec![1])))
        .unwrap();
    assert_eq!(mcp.command, "fixture-mcp");
    assert_eq!(mcp.args, vec!["fixture-mcp".to_string()]);

    // debug adapters
    let scenario = ext
        .dap_config_to_scenario(DebugConfig {
            label: "Run".into(),
            adapter: "fixture-dap".into(),
            request: DebugRequest::Launch(LaunchRequest {
                program: "main.fx".into(),
                cwd: None,
                args: vec![],
                envs: vec![],
            }),
            stop_on_entry: None,
        })
        .unwrap();
    assert!(scenario.config.contains("main.fx"));
    let binary = ext
        .get_dap_binary(
            "fixture-dap",
            DebugTaskDefinition {
                label: scenario.label,
                adapter: scenario.adapter,
                config: scenario.config,
                tcp_connection: None,
            },
            None,
            wt,
        )
        .unwrap();
    assert_eq!(binary.command.as_deref(), Some("fixture-dap"));
    assert!(binary.request_args.configuration.contains("main.fx"));
    assert!(matches!(
        ext.dap_request_kind("fixture-dap", "{}").unwrap(),
        StartDebuggingRequestArgumentsRequest::Launch
    ));
}

#[test]
fn lsp_settings_reach_the_extension() {
    let tmp = tempfile::tempdir().unwrap();
    let (_host, ext) = host(
        tmp.path(),
        Some(r#"{ "lsp": { "fixture-ls": { "binary": { "path": "/opt/fx" } } }, }"#),
    );
    let wt: Arc<dyn WorktreeDelegate> = Arc::new(LocalWorktree::new(tmp.path()));
    let cmd = ext
        .language_server_command("fixture-ls", "Fixture", wt)
        .unwrap();
    assert_eq!(cmd.command, "/opt/fx");
    assert_eq!(cmd.args, vec!["--from-settings".to_string()]);
}

#[test]
fn errors_from_the_extension_come_back_as_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let (_host, ext) = host(tmp.path(), None);
    // no marker.txt in this worktree
    let wt: Arc<dyn WorktreeDelegate> = Arc::new(LocalWorktree::new(&tmp.path().join("none")));
    assert!(ext
        .language_server_command("fixture-ls", "Fixture", wt)
        .is_err());
}

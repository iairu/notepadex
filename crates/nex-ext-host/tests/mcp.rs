//! The MCP client against `nex-fake-mcp`.

use nex_ext_host::mcp::McpClient;
use serde_json::json;
use std::path::Path;

#[test]
fn tools_prompts_and_resources() {
    let exe = env!("CARGO_BIN_EXE_nex-fake-mcp");
    let c = McpClient::start(Path::new(exe), &[], &[], None).unwrap();
    assert_eq!(c.server_name(), "fake-mcp 1.0");
    let tools = c.tools().unwrap();
    assert_eq!(tools[0].name, "echo");
    assert_eq!(tools[0].detail["properties"]["text"]["type"], "string");
    assert_eq!(c.call_tool("echo", json!({"text": "hi"})).unwrap(), "hi");
    let prompts = c.prompts().unwrap();
    assert_eq!(prompts[0].name, "greet");
    assert_eq!(
        c.get_prompt("greet", json!({"who": "Ada"})).unwrap(),
        "## user\n\nHello, Ada"
    );
    let resources = c.resources().unwrap();
    assert_eq!(resources[0].detail["uri"], "file:///readme");
    assert_eq!(c.read_resource("file:///readme").unwrap(), "the readme");
    assert!(c
        .request("nope", json!({}), std::time::Duration::from_secs(5))
        .is_err());
}

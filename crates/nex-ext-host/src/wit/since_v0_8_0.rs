//! The newest extension API: every older version forwards to it.
//!
//! Ported from zedex's `extension_host` (`wasm_host/wit/since_v0_8_0.rs`),
//! with the async runtime, gpui and the project model taken out: calls run
//! synchronously on the extension's own thread.

use crate::extension::{KeyValueStoreDelegate, ProjectDelegate, WorktreeDelegate};
use crate::{http, permissions, wit::ToWasmtimeResult, HostStatus, WasmState};
use anyhow::{bail, Context as _, Result};
use semver::Version;
use std::{
    env,
    io::Read,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};
use wasmtime::component::{Linker, Resource};

pub const MIN_VERSION: Version = Version::new(0, 8, 0);
pub const MAX_VERSION: Version = Version::new(0, 8, 0);

wasmtime::component::bindgen!({
    imports: {
        default: trappable,
    },
    path: "wit/since_v0.8.0",
    with: {
         "worktree": ExtensionWorktree,
         "project": ExtensionProject,
         "key-value-store": ExtensionKeyValueStore,
         "zed:extension/http-client.http-response-stream": ExtensionHttpResponseStream
    },
});

pub use self::zed::extension::*;

mod settings {
    #![allow(dead_code)]
    include!("../../wit/since_v0.8.0/settings.rs");
}

pub type ExtensionWorktree = Arc<dyn WorktreeDelegate>;
pub type ExtensionProject = Arc<dyn ProjectDelegate>;
pub type ExtensionKeyValueStore = Arc<dyn KeyValueStoreDelegate>;
pub type ExtensionHttpResponseStream = Arc<Mutex<Box<dyn Read + Send>>>;

pub fn linker() -> &'static Linker<WasmState> {
    static LINKER: OnceLock<Linker<WasmState>> = OnceLock::new();
    LINKER.get_or_init(|| {
        super::new_linker(|linker| Extension::add_to_linker::<_, WasmState>(linker, |s| s))
    })
}

impl From<Range> for std::ops::Range<usize> {
    fn from(range: Range) -> Self {
        range.start as usize..range.end as usize
    }
}

impl From<dap::IpAddress> for IpAddr {
    fn from(value: dap::IpAddress) -> Self {
        match value {
            dap::IpAddress::Ipv4((a, b, c, d)) => IpAddr::V4(Ipv4Addr::new(a, b, c, d)),
            dap::IpAddress::Ipv6((a, b, c, d, e, f, g, h)) => {
                IpAddr::V6(Ipv6Addr::new(a, b, c, d, e, f, g, h))
            }
        }
    }
}

impl From<IpAddr> for dap::IpAddress {
    fn from(value: IpAddr) -> Self {
        match value {
            IpAddr::V4(v4) => {
                let [a, b, c, d] = v4.octets();
                Self::Ipv4((a, b, c, d))
            }
            IpAddr::V6(v6) => {
                let [a, b, c, d, e, f, g, h] = v6.segments();
                Self::Ipv6((a, b, c, d, e, f, g, h))
            }
        }
    }
}

impl HostKeyValueStore for WasmState {
    fn insert(
        &mut self,
        kv_store: Resource<ExtensionKeyValueStore>,
        key: String,
        value: String,
    ) -> wasmtime::Result<Result<(), String>> {
        let kv_store = self.table.get(&kv_store)?;
        kv_store.insert(key, value).to_wasmtime_result()
    }

    fn drop(&mut self, _worktree: Resource<ExtensionKeyValueStore>) -> wasmtime::Result<()> {
        // Only borrows of key-value stores are handed out.
        Ok(())
    }
}

impl HostProject for WasmState {
    fn worktree_ids(&mut self, project: Resource<ExtensionProject>) -> wasmtime::Result<Vec<u64>> {
        let project = self.table.get(&project)?;
        Ok(project.worktree_ids())
    }

    fn drop(&mut self, _project: Resource<Project>) -> wasmtime::Result<()> {
        Ok(())
    }
}

impl HostWorktree for WasmState {
    fn id(&mut self, delegate: Resource<Arc<dyn WorktreeDelegate>>) -> wasmtime::Result<u64> {
        let delegate = self.table.get(&delegate)?;
        Ok(delegate.id())
    }

    fn root_path(
        &mut self,
        delegate: Resource<Arc<dyn WorktreeDelegate>>,
    ) -> wasmtime::Result<String> {
        let delegate = self.table.get(&delegate)?;
        Ok(delegate.root_path())
    }

    fn read_text_file(
        &mut self,
        delegate: Resource<Arc<dyn WorktreeDelegate>>,
        path: String,
    ) -> wasmtime::Result<Result<String, String>> {
        let _pause = self.pause();
        let delegate = self.table.get(&delegate)?;
        Ok(delegate.read_text_file(&path).map_err(|e| e.to_string()))
    }

    fn shell_env(
        &mut self,
        delegate: Resource<Arc<dyn WorktreeDelegate>>,
    ) -> wasmtime::Result<EnvVars> {
        let _pause = self.pause();
        let delegate = self.table.get(&delegate)?;
        Ok(delegate.shell_env())
    }

    fn which(
        &mut self,
        delegate: Resource<Arc<dyn WorktreeDelegate>>,
        binary_name: String,
    ) -> wasmtime::Result<Option<String>> {
        let _pause = self.pause();
        let delegate = self.table.get(&delegate)?;
        Ok(delegate.which(&binary_name))
    }

    fn drop(&mut self, _worktree: Resource<Worktree>) -> wasmtime::Result<()> {
        Ok(())
    }
}

impl common::Host for WasmState {}

impl http_client::Host for WasmState {
    fn fetch(
        &mut self,
        request: http_client::HttpRequest,
    ) -> wasmtime::Result<Result<http_client::HttpResponse, String>> {
        let _pause = self.pause();
        (|| -> Result<http_client::HttpResponse> {
            let response = send(self, &request)?;
            let headers = response.headers.clone();
            let mut body = Vec::new();
            response
                .body
                .take(512 * 1024 * 1024)
                .read_to_end(&mut body)
                .with_context(|| format!("reading {}", request.url))?;
            Ok(http_client::HttpResponse { headers, body })
        })()
        .to_wasmtime_result()
    }

    fn fetch_stream(
        &mut self,
        request: http_client::HttpRequest,
    ) -> wasmtime::Result<Result<Resource<ExtensionHttpResponseStream>, String>> {
        let _pause = self.pause();
        match send(self, &request) {
            Ok(response) => {
                let stream: ExtensionHttpResponseStream = Arc::new(Mutex::new(response.body));
                Ok(Ok(self.table.push(stream)?))
            }
            Err(e) => Ok(Err(format!("{e:#}"))),
        }
    }
}

fn send(state: &WasmState, request: &http_client::HttpRequest) -> Result<http::Response> {
    let method = match request.method {
        http_client::HttpMethod::Get => "GET",
        http_client::HttpMethod::Post => "POST",
        http_client::HttpMethod::Put => "PUT",
        http_client::HttpMethod::Delete => "DELETE",
        http_client::HttpMethod::Head => "HEAD",
        http_client::HttpMethod::Options => "OPTIONS",
        http_client::HttpMethod::Patch => "PATCH",
    };
    let asked = permissions::web(method, &request.url, request.body.is_some());
    state.ask(&asked.map_err(anyhow::Error::msg)?)?;
    let redirects = match request.redirect_policy {
        http_client::RedirectPolicy::NoFollow => 0,
        http_client::RedirectPolicy::FollowLimit(n) => n,
        http_client::RedirectPolicy::FollowAll => 64,
    };
    let response = http::send(
        method,
        &request.url,
        &request.headers,
        request.body.as_deref(),
        redirects,
    )?;
    if response.status >= 400 {
        bail!(
            "failed to fetch '{}': status code {}",
            request.url,
            response.status
        )
    }
    Ok(response)
}

impl http_client::HostHttpResponseStream for WasmState {
    fn next_chunk(
        &mut self,
        resource: Resource<ExtensionHttpResponseStream>,
    ) -> wasmtime::Result<Result<Option<Vec<u8>>, String>> {
        let _pause = self.pause();
        let stream = self.table.get(&resource)?.clone();
        let mut body = stream.lock().unwrap_or_else(|e| e.into_inner());
        let mut buffer = vec![0; 8192];
        match body.read(&mut buffer) {
            Ok(0) => Ok(Ok(None)),
            Ok(n) => {
                buffer.truncate(n);
                Ok(Ok(Some(buffer)))
            }
            Err(e) => Ok(Err(e.to_string())),
        }
    }

    fn drop(&mut self, resource: Resource<ExtensionHttpResponseStream>) -> wasmtime::Result<()> {
        let _ = self.table.delete(resource);
        Ok(())
    }
}

impl nodejs::Host for WasmState {
    fn node_binary_path(&mut self) -> wasmtime::Result<Result<String, String>> {
        let _pause = self.pause();
        self.report(HostStatus::Busy("Looking for Node.js".into()));
        if let Some(server) = &self.host.server {
            let found = nex_core::ssh::which(server, "node").ok_or_else(|| {
                format!(
                    "Node.js is not installed on {}",
                    nex_core::there::label(server)
                )
            });
            return Ok(found);
        }
        // (npm is not needed for this, only node)
        if nex_lsp::install::which("node", None, "").is_none() {
            if let Err(e) = self.grant_node() {
                return Ok(Err(e.to_string()));
            }
        }
        let result = crate::node::node_binary(&self.host.install_dir)
            .map(|p| p.to_string_lossy().into_owned());
        Ok(result)
    }

    fn npm_package_latest_version(
        &mut self,
        package_name: String,
    ) -> wasmtime::Result<Result<String, String>> {
        let _pause = self.pause();
        Ok(crate::node::npm_latest_version(&package_name))
    }

    fn npm_package_installed_version(
        &mut self,
        package_name: String,
    ) -> wasmtime::Result<Result<Option<String>, String>> {
        Ok(crate::node::npm_installed_version(
            &self.work_dir(),
            &package_name,
        ))
    }

    fn npm_install_package(
        &mut self,
        package_name: String,
        version: String,
    ) -> wasmtime::Result<Result<(), String>> {
        let _pause = self.pause();
        let asked = permissions::npm(&package_name, &version)
            .map_err(anyhow::Error::msg)
            .and_then(|r| self.ask(&r))
            .and_then(|()| self.grant_node());
        if let Err(e) = asked {
            return Ok(Err(e.to_string()));
        }
        self.report(HostStatus::Busy(format!(
            "Installing {package_name}@{version}"
        )));
        let platform = match self.host.server.as_ref().map(nex_core::there::platform) {
            Some(Err(e)) => return Ok(Err(e)),
            Some(Ok(p)) => Some(p),
            None => None,
        };
        Ok(crate::node::npm_install(
            &self.host.install_dir,
            &self.work_dir(),
            &package_name,
            &version,
            platform,
        ))
    }
}

impl lsp::Host for WasmState {}

impl github::Host for WasmState {
    fn latest_github_release(
        &mut self,
        repo: String,
        options: github::GithubReleaseOptions,
    ) -> wasmtime::Result<Result<github::GithubRelease, String>> {
        let _pause = self.pause();
        crate::github::latest_release(&repo, options.require_assets, options.pre_release)
            .to_wasmtime_result()
    }

    fn github_release_by_tag_name(
        &mut self,
        repo: String,
        tag: String,
    ) -> wasmtime::Result<Result<github::GithubRelease, String>> {
        let _pause = self.pause();
        crate::github::release_by_tag(&repo, &tag).to_wasmtime_result()
    }
}

impl platform::Host for WasmState {
    fn current_platform(&mut self) -> wasmtime::Result<(platform::Os, platform::Architecture)> {
        let _pause = self.pause();
        let (os, arch) = match &self.host.server {
            Some(server) => {
                let p = nex_core::there::platform(server).map_err(wasmtime::Error::msg)?;
                let (os, arch) = p.split_once('-').unwrap_or((p, ""));
                (os, if arch == "arm64" { "aarch64" } else { "x86_64" })
            }
            None => (env::consts::OS, env::consts::ARCH),
        };
        Ok((
            match os {
                "macos" => platform::Os::Mac,
                "linux" => platform::Os::Linux,
                "windows" => platform::Os::Windows,
                _ => return Err(wasmtime::Error::msg("unsupported os")),
            },
            match arch {
                "aarch64" => platform::Architecture::Aarch64,
                "x86_64" => platform::Architecture::X8664,
                _ => return Err(wasmtime::Error::msg("unsupported architecture")),
            },
        ))
    }
}

impl process::Host for WasmState {
    fn run_command(
        &mut self,
        command: process::Command,
    ) -> wasmtime::Result<Result<process::Output, String>> {
        let _pause = self.pause();
        (|| -> Result<process::Output> {
            self.grant_exec(&command.command, &command.args, &command.env)?;
            let mut cmd = match &self.host.server {
                Some(server) => crate::there::command_line(
                    server,
                    &command.command,
                    &command.args,
                    &command.env,
                ),
                None => {
                    let mut cmd = std::process::Command::new(&command.command);
                    cmd.args(&command.args).envs(command.env);
                    crate::hide_console(&mut cmd);
                    cmd
                }
            };
            let output = cmd
                .output()
                .with_context(|| format!("running {}", command.command))?;
            Ok(process::Output {
                status: output.status.code(),
                stdout: output.stdout,
                stderr: output.stderr,
            })
        })()
        .to_wasmtime_result()
    }
}

impl slash_command::Host for WasmState {}

impl context_server::Host for WasmState {}

impl dap::Host for WasmState {
    fn resolve_tcp_template(
        &mut self,
        template: dap::TcpArgumentsTemplate,
    ) -> wasmtime::Result<Result<dap::TcpArguments, String>> {
        let _pause = self.pause();
        (|| -> Result<dap::TcpArguments> {
            let host: IpAddr = template
                .host
                .map(Into::into)
                .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
            let port = match template.port {
                Some(port) => port,
                None => match &self.host.server {
                    Some(server) => {
                        nex_core::there::free_port(server).map_err(anyhow::Error::msg)?
                    }
                    None => std::net::TcpListener::bind((host, 0))?.local_addr()?.port(),
                },
            };
            Ok(dap::TcpArguments {
                port,
                host: host.into(),
                timeout: template.timeout,
            })
        })()
        .to_wasmtime_result()
    }
}

impl ExtensionImports for WasmState {
    fn get_settings(
        &mut self,
        _location: Option<self::SettingsLocation>,
        category: String,
        key: Option<String>,
    ) -> wasmtime::Result<Result<String, String>> {
        (|| -> Result<String> {
            let all = self.host.settings();
            let entry = |section: &str| {
                key.as_ref()
                    .and_then(|k| all.get(section).and_then(|s| s.get(k)))
                    .cloned()
                    .unwrap_or(serde_json::Value::Null)
            };
            match category.as_str() {
                "language" => {
                    let l = entry("languages");
                    let tab_size = l
                        .get("tab_size")
                        .and_then(|v| v.as_u64())
                        .and_then(|v| std::num::NonZeroU32::new(v as u32))
                        .unwrap_or(std::num::NonZeroU32::new(4).unwrap());
                    Ok(serde_json::to_string(&settings::LanguageSettings {
                        tab_size,
                        hard_tabs: l
                            .get("hard_tabs")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                        preferred_line_length: l
                            .get("preferred_line_length")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(80) as u32,
                    })?)
                }
                "lsp" => {
                    let l = entry("lsp");
                    let settings: settings::LspSettings = if l.is_null() {
                        Default::default()
                    } else {
                        serde_json::from_value(l).context("settings.json: lsp")?
                    };
                    Ok(serde_json::to_string(&settings)?)
                }
                "context_servers" => {
                    let c = entry("context_servers");
                    let settings: settings::ContextServerSettings = if c.is_null() {
                        Default::default()
                    } else {
                        serde_json::from_value(c).context("settings.json: context_servers")?
                    };
                    Ok(serde_json::to_string(&settings)?)
                }
                _ => bail!("Unknown settings category: {category}"),
            }
        })()
        .to_wasmtime_result()
    }

    fn set_language_server_installation_status(
        &mut self,
        server_name: String,
        status: LanguageServerInstallationStatus,
    ) -> wasmtime::Result<()> {
        self.report(match status {
            LanguageServerInstallationStatus::CheckingForUpdate => {
                HostStatus::Busy(format!("{server_name}: checking for an update"))
            }
            LanguageServerInstallationStatus::Downloading => {
                HostStatus::Busy(format!("{server_name}: downloading"))
            }
            LanguageServerInstallationStatus::None => HostStatus::Idle,
            LanguageServerInstallationStatus::Failed(error) => {
                HostStatus::Failed(format!("{server_name}: {error}"))
            }
        });
        Ok(())
    }

    fn download_file(
        &mut self,
        url: String,
        path: String,
        file_type: DownloadedFileType,
    ) -> wasmtime::Result<Result<(), String>> {
        let _pause = self.pause();
        (|| -> Result<()> {
            let destination = self.writeable_path(Path::new(&path))?;
            let asked = permissions::web("GET", &url, false);
            self.ask(&asked.map_err(anyhow::Error::msg)?)?;
            self.report(HostStatus::Busy(format!("Downloading {url}")));
            let kind = match file_type {
                DownloadedFileType::Uncompressed => crate::archive::Kind::Plain,
                DownloadedFileType::Gzip => crate::archive::Kind::Gzip,
                DownloadedFileType::GzipTar => crate::archive::Kind::GzipTar,
                DownloadedFileType::Zip => crate::archive::Kind::Zip,
                DownloadedFileType::Bzip2 => crate::archive::Kind::Bzip2,
                DownloadedFileType::Bzip2Tar => crate::archive::Kind::Bzip2Tar,
            };
            let response = http::send("GET", &url, &[], None, 16)?;
            anyhow::ensure!(
                response.status < 400,
                "download failed with status {}",
                response.status
            );
            // what GitHub listed has to be what arrived
            let mut body = response.body;
            if let Some(sha256) = crate::github::digest(&url) {
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut body, &mut bytes)?;
                let name = url.rsplit('/').next().unwrap_or(&url);
                nex_lsp::pins::check(name, &bytes, &sha256).map_err(anyhow::Error::msg)?;
                body = Box::new(std::io::Cursor::new(bytes));
            }
            crate::archive::extract(kind, body, &destination)
                .with_context(|| format!("unpacking {url} into {path}"))
        })()
        .to_wasmtime_result()
    }

    fn make_file_executable(&mut self, path: String) -> wasmtime::Result<Result<(), String>> {
        (|| -> Result<()> {
            let path: PathBuf = self.writeable_path(Path::new(&path))?;
            crate::archive::make_executable(&path)
                .with_context(|| format!("setting permissions for path {path:?}"))
        })()
        .to_wasmtime_result()
    }
}

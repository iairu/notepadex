mod since_v0_0_1;
mod since_v0_0_4;
mod since_v0_0_6;
mod since_v0_1_0;
mod since_v0_2_0;
mod since_v0_3_0;
mod since_v0_4_0;
mod since_v0_5_0;
mod since_v0_6_0;
pub(crate) mod since_v0_8_0;

use crate::extension::{KeyValueStoreDelegate, LanguageServerName, WorktreeDelegate};

use super::WasmState;
use anyhow::{Context as _, Result};
use semver::Version;
pub(crate) use since_v0_8_0 as latest;
use std::{ops::RangeInclusive, sync::Arc};
use wasmtime::{
    component::{Component, Linker, Resource},
    Store,
};

pub use latest::{
    zed::extension::context_server::ContextServerConfiguration,
    zed::extension::dap::{
        AttachRequest, BuildTaskDefinition, BuildTaskDefinitionTemplatePayload, LaunchRequest,
        TaskTemplate, TcpArguments, TcpArgumentsTemplate,
    },
    zed::extension::lsp::{
        Completion, CompletionKind, CompletionLabelDetails, InsertTextFormat, Symbol, SymbolKind,
    },
    zed::extension::slash_command::SlashCommandOutputSection,
    CodeLabel, CodeLabelSpan, CodeLabelSpanLiteral, Command, DebugAdapterBinary, DebugConfig,
    DebugRequest, DebugScenario, DebugTaskDefinition, ExtensionProject, Range as LabelRange,
    SlashCommand, SlashCommandArgumentCompletion, SlashCommandOutput,
    StartDebuggingRequestArgumentsRequest,
};
pub use since_v0_0_4::LanguageServerConfig;

pub fn new_linker(
    f: impl FnOnce(&mut Linker<WasmState>) -> wasmtime::Result<()>,
) -> Linker<WasmState> {
    let mut linker = Linker::new(super::wasm_engine());
    wasmtime_wasi::p2::add_to_linker_sync(&mut linker).unwrap();
    f(&mut linker).unwrap();
    linker
}

/// The Wasm API versions NotepadEX runs: every released one, and 0.8.0.
pub fn wasm_api_version_range() -> RangeInclusive<Version> {
    since_v0_0_1::MIN_VERSION..=latest::MAX_VERSION
}

pub fn is_supported_wasm_api_version(version: &Version) -> bool {
    wasm_api_version_range().contains(version)
}

pub enum Extension {
    V0_8_0(since_v0_8_0::Extension),
    V0_6_0(since_v0_6_0::Extension),
    V0_5_0(since_v0_5_0::Extension),
    V0_4_0(since_v0_4_0::Extension),
    V0_3_0(since_v0_3_0::Extension),
    V0_2_0(since_v0_2_0::Extension),
    V0_1_0(since_v0_1_0::Extension),
    V0_0_6(since_v0_0_6::Extension),
    V0_0_4(since_v0_0_4::Extension),
    V0_0_1(since_v0_0_1::Extension),
}

#[allow(dead_code)] // the whole API, as zedex has it
impl Extension {
    pub fn instantiate(
        store: &mut Store<WasmState>,
        version: Version,
        component: &Component,
    ) -> Result<Self> {
        if version >= latest::MIN_VERSION {
            let extension = latest::Extension::instantiate(store, component, latest::linker())
                .map_err(anyhow::Error::from)
                .context("failed to instantiate wasm extension")?;
            Ok(Self::V0_8_0(extension))
        } else if version >= since_v0_6_0::MIN_VERSION {
            let extension =
                since_v0_6_0::Extension::instantiate(store, component, since_v0_6_0::linker())
                    .map_err(anyhow::Error::from)
                    .context("failed to instantiate wasm extension")?;
            Ok(Self::V0_6_0(extension))
        } else if version >= since_v0_5_0::MIN_VERSION {
            let extension =
                since_v0_5_0::Extension::instantiate(store, component, since_v0_5_0::linker())
                    .map_err(anyhow::Error::from)
                    .context("failed to instantiate wasm extension")?;
            Ok(Self::V0_5_0(extension))
        } else if version >= since_v0_4_0::MIN_VERSION {
            let extension =
                since_v0_4_0::Extension::instantiate(store, component, since_v0_4_0::linker())
                    .map_err(anyhow::Error::from)
                    .context("failed to instantiate wasm extension")?;
            Ok(Self::V0_4_0(extension))
        } else if version >= since_v0_3_0::MIN_VERSION {
            let extension =
                since_v0_3_0::Extension::instantiate(store, component, since_v0_3_0::linker())
                    .map_err(anyhow::Error::from)
                    .context("failed to instantiate wasm extension")?;
            Ok(Self::V0_3_0(extension))
        } else if version >= since_v0_2_0::MIN_VERSION {
            let extension =
                since_v0_2_0::Extension::instantiate(store, component, since_v0_2_0::linker())
                    .map_err(anyhow::Error::from)
                    .context("failed to instantiate wasm extension")?;
            Ok(Self::V0_2_0(extension))
        } else if version >= since_v0_1_0::MIN_VERSION {
            let extension =
                since_v0_1_0::Extension::instantiate(store, component, since_v0_1_0::linker())
                    .map_err(anyhow::Error::from)
                    .context("failed to instantiate wasm extension")?;
            Ok(Self::V0_1_0(extension))
        } else if version >= since_v0_0_6::MIN_VERSION {
            let extension =
                since_v0_0_6::Extension::instantiate(store, component, since_v0_0_6::linker())
                    .map_err(anyhow::Error::from)
                    .context("failed to instantiate wasm extension")?;
            Ok(Self::V0_0_6(extension))
        } else if version >= since_v0_0_4::MIN_VERSION {
            let extension =
                since_v0_0_4::Extension::instantiate(store, component, since_v0_0_4::linker())
                    .map_err(anyhow::Error::from)
                    .context("failed to instantiate wasm extension")?;
            Ok(Self::V0_0_4(extension))
        } else {
            let extension =
                since_v0_0_1::Extension::instantiate(store, component, since_v0_0_1::linker())
                    .map_err(anyhow::Error::from)
                    .context("failed to instantiate wasm extension")?;
            Ok(Self::V0_0_1(extension))
        }
    }

    pub fn call_init_extension(&self, store: &mut Store<WasmState>) -> wasmtime::Result<()> {
        match self {
            Extension::V0_8_0(ext) => ext.call_init_extension(store),
            Extension::V0_6_0(ext) => ext.call_init_extension(store),
            Extension::V0_5_0(ext) => ext.call_init_extension(store),
            Extension::V0_4_0(ext) => ext.call_init_extension(store),
            Extension::V0_3_0(ext) => ext.call_init_extension(store),
            Extension::V0_2_0(ext) => ext.call_init_extension(store),
            Extension::V0_1_0(ext) => ext.call_init_extension(store),
            Extension::V0_0_6(ext) => ext.call_init_extension(store),
            Extension::V0_0_4(ext) => ext.call_init_extension(store),
            Extension::V0_0_1(ext) => ext.call_init_extension(store),
        }
    }

    pub fn call_language_server_command(
        &self,
        store: &mut Store<WasmState>,
        language_server_id: &LanguageServerName,
        language_name: &str,
        resource: Resource<Arc<dyn WorktreeDelegate>>,
    ) -> wasmtime::Result<Result<Command, String>> {
        match self {
            Extension::V0_8_0(ext) => {
                ext.call_language_server_command(store, &language_server_id.0, resource)
            }
            Extension::V0_6_0(ext) => {
                ext.call_language_server_command(store, &language_server_id.0, resource)
            }
            Extension::V0_5_0(ext) => {
                ext.call_language_server_command(store, &language_server_id.0, resource)
            }
            Extension::V0_4_0(ext) => {
                ext.call_language_server_command(store, &language_server_id.0, resource)
            }
            Extension::V0_3_0(ext) => {
                ext.call_language_server_command(store, &language_server_id.0, resource)
            }
            Extension::V0_2_0(ext) => Ok(ext
                .call_language_server_command(store, &language_server_id.0, resource)?
                .map(|command| command.into())),
            Extension::V0_1_0(ext) => Ok(ext
                .call_language_server_command(store, &language_server_id.0, resource)?
                .map(|command| command.into())),
            Extension::V0_0_6(ext) => Ok(ext
                .call_language_server_command(store, &language_server_id.0, resource)?
                .map(|command| command.into())),
            Extension::V0_0_4(ext) => Ok(ext
                .call_language_server_command(
                    store,
                    &LanguageServerConfig {
                        name: language_server_id.0.to_string(),
                        language_name: language_name.to_string(),
                    },
                    resource,
                )?
                .map(|command| command.into())),
            Extension::V0_0_1(ext) => Ok(ext
                .call_language_server_command(
                    store,
                    &LanguageServerConfig {
                        name: language_server_id.0.to_string(),
                        language_name: language_name.to_string(),
                    }
                    .into(),
                    resource,
                )?
                .map(|command| command.into())),
        }
    }

    pub fn call_language_server_initialization_options(
        &self,
        store: &mut Store<WasmState>,
        language_server_id: &LanguageServerName,
        language_name: &str,
        resource: Resource<Arc<dyn WorktreeDelegate>>,
    ) -> wasmtime::Result<Result<Option<String>, String>> {
        match self {
            Extension::V0_8_0(ext) => ext.call_language_server_initialization_options(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_6_0(ext) => ext.call_language_server_initialization_options(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_5_0(ext) => ext.call_language_server_initialization_options(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_4_0(ext) => ext.call_language_server_initialization_options(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_3_0(ext) => ext.call_language_server_initialization_options(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_2_0(ext) => ext.call_language_server_initialization_options(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_1_0(ext) => ext.call_language_server_initialization_options(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_0_6(ext) => ext.call_language_server_initialization_options(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_0_4(ext) => ext.call_language_server_initialization_options(
                store,
                &LanguageServerConfig {
                    name: language_server_id.0.to_string(),
                    language_name: language_name.to_string(),
                },
                resource,
            ),
            Extension::V0_0_1(ext) => ext.call_language_server_initialization_options(
                store,
                &LanguageServerConfig {
                    name: language_server_id.0.to_string(),
                    language_name: language_name.to_string(),
                }
                .into(),
                resource,
            ),
        }
    }

    pub fn call_language_server_workspace_configuration(
        &self,
        store: &mut Store<WasmState>,
        language_server_id: &LanguageServerName,
        resource: Resource<Arc<dyn WorktreeDelegate>>,
    ) -> wasmtime::Result<Result<Option<String>, String>> {
        match self {
            Extension::V0_8_0(ext) => ext.call_language_server_workspace_configuration(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_6_0(ext) => ext.call_language_server_workspace_configuration(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_5_0(ext) => ext.call_language_server_workspace_configuration(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_4_0(ext) => ext.call_language_server_workspace_configuration(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_3_0(ext) => ext.call_language_server_workspace_configuration(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_2_0(ext) => ext.call_language_server_workspace_configuration(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_1_0(ext) => ext.call_language_server_workspace_configuration(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_0_6(ext) => ext.call_language_server_workspace_configuration(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_0_4(_) | Extension::V0_0_1(_) => Ok(Ok(None)),
        }
    }

    pub fn call_language_server_initialization_options_schema(
        &self,
        store: &mut Store<WasmState>,
        language_server_id: &LanguageServerName,
        resource: Resource<Arc<dyn WorktreeDelegate>>,
    ) -> wasmtime::Result<Option<String>> {
        match self {
            Extension::V0_8_0(ext) => ext.call_language_server_initialization_options_schema(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_6_0(_)
            | Extension::V0_5_0(_)
            | Extension::V0_4_0(_)
            | Extension::V0_3_0(_)
            | Extension::V0_2_0(_)
            | Extension::V0_1_0(_)
            | Extension::V0_0_6(_)
            | Extension::V0_0_4(_)
            | Extension::V0_0_1(_) => Ok(None),
        }
    }

    pub fn call_language_server_workspace_configuration_schema(
        &self,
        store: &mut Store<WasmState>,
        language_server_id: &LanguageServerName,
        resource: Resource<Arc<dyn WorktreeDelegate>>,
    ) -> wasmtime::Result<Option<String>> {
        match self {
            Extension::V0_8_0(ext) => ext.call_language_server_workspace_configuration_schema(
                store,
                &language_server_id.0,
                resource,
            ),
            Extension::V0_6_0(_)
            | Extension::V0_5_0(_)
            | Extension::V0_4_0(_)
            | Extension::V0_3_0(_)
            | Extension::V0_2_0(_)
            | Extension::V0_1_0(_)
            | Extension::V0_0_6(_)
            | Extension::V0_0_4(_)
            | Extension::V0_0_1(_) => Ok(None),
        }
    }

    pub fn call_language_server_additional_initialization_options(
        &self,
        store: &mut Store<WasmState>,
        language_server_id: &LanguageServerName,
        target_language_server_id: &LanguageServerName,
        resource: Resource<Arc<dyn WorktreeDelegate>>,
    ) -> wasmtime::Result<Result<Option<String>, String>> {
        match self {
            Extension::V0_8_0(ext) => ext.call_language_server_additional_initialization_options(
                store,
                &language_server_id.0,
                &target_language_server_id.0,
                resource,
            ),
            Extension::V0_6_0(ext) => ext.call_language_server_additional_initialization_options(
                store,
                &language_server_id.0,
                &target_language_server_id.0,
                resource,
            ),
            Extension::V0_5_0(ext) => ext.call_language_server_additional_initialization_options(
                store,
                &language_server_id.0,
                &target_language_server_id.0,
                resource,
            ),
            Extension::V0_4_0(ext) => ext.call_language_server_additional_initialization_options(
                store,
                &language_server_id.0,
                &target_language_server_id.0,
                resource,
            ),
            Extension::V0_3_0(_)
            | Extension::V0_2_0(_)
            | Extension::V0_1_0(_)
            | Extension::V0_0_6(_)
            | Extension::V0_0_4(_)
            | Extension::V0_0_1(_) => Ok(Ok(None)),
        }
    }

    pub fn call_language_server_additional_workspace_configuration(
        &self,
        store: &mut Store<WasmState>,
        language_server_id: &LanguageServerName,
        target_language_server_id: &LanguageServerName,
        resource: Resource<Arc<dyn WorktreeDelegate>>,
    ) -> wasmtime::Result<Result<Option<String>, String>> {
        match self {
            Extension::V0_8_0(ext) => ext.call_language_server_additional_workspace_configuration(
                store,
                &language_server_id.0,
                &target_language_server_id.0,
                resource,
            ),
            Extension::V0_6_0(ext) => ext.call_language_server_additional_workspace_configuration(
                store,
                &language_server_id.0,
                &target_language_server_id.0,
                resource,
            ),
            Extension::V0_5_0(ext) => ext.call_language_server_additional_workspace_configuration(
                store,
                &language_server_id.0,
                &target_language_server_id.0,
                resource,
            ),
            Extension::V0_4_0(ext) => ext.call_language_server_additional_workspace_configuration(
                store,
                &language_server_id.0,
                &target_language_server_id.0,
                resource,
            ),
            Extension::V0_3_0(_)
            | Extension::V0_2_0(_)
            | Extension::V0_1_0(_)
            | Extension::V0_0_6(_)
            | Extension::V0_0_4(_)
            | Extension::V0_0_1(_) => Ok(Ok(None)),
        }
    }

    pub fn call_labels_for_completions(
        &self,
        store: &mut Store<WasmState>,
        language_server_id: &LanguageServerName,
        completions: Vec<latest::Completion>,
    ) -> wasmtime::Result<Result<Vec<Option<CodeLabel>>, String>> {
        match self {
            Extension::V0_8_0(ext) => {
                ext.call_labels_for_completions(store, &language_server_id.0, &completions)
            }
            Extension::V0_6_0(ext) => Ok(ext
                .call_labels_for_completions(
                    store,
                    &language_server_id.0,
                    &completions.into_iter().map(Into::into).collect::<Vec<_>>(),
                )?
                .map(|labels| {
                    labels
                        .into_iter()
                        .map(|label| label.map(Into::into))
                        .collect()
                })),
            Extension::V0_5_0(ext) => Ok(ext
                .call_labels_for_completions(
                    store,
                    &language_server_id.0,
                    &completions.into_iter().map(Into::into).collect::<Vec<_>>(),
                )?
                .map(|labels| {
                    labels
                        .into_iter()
                        .map(|label| label.map(Into::into))
                        .collect()
                })),
            Extension::V0_4_0(ext) => Ok(ext
                .call_labels_for_completions(
                    store,
                    &language_server_id.0,
                    &completions.into_iter().map(Into::into).collect::<Vec<_>>(),
                )?
                .map(|labels| {
                    labels
                        .into_iter()
                        .map(|label| label.map(Into::into))
                        .collect()
                })),
            Extension::V0_3_0(ext) => Ok(ext
                .call_labels_for_completions(
                    store,
                    &language_server_id.0,
                    &completions.into_iter().map(Into::into).collect::<Vec<_>>(),
                )?
                .map(|labels| {
                    labels
                        .into_iter()
                        .map(|label| label.map(Into::into))
                        .collect()
                })),
            Extension::V0_2_0(ext) => Ok(ext
                .call_labels_for_completions(
                    store,
                    &language_server_id.0,
                    &completions.into_iter().map(Into::into).collect::<Vec<_>>(),
                )?
                .map(|labels| {
                    labels
                        .into_iter()
                        .map(|label| label.map(Into::into))
                        .collect()
                })),
            Extension::V0_1_0(ext) => Ok(ext
                .call_labels_for_completions(
                    store,
                    &language_server_id.0,
                    &completions.into_iter().map(Into::into).collect::<Vec<_>>(),
                )?
                .map(|labels| {
                    labels
                        .into_iter()
                        .map(|label| label.map(Into::into))
                        .collect()
                })),
            Extension::V0_0_6(ext) => Ok(ext
                .call_labels_for_completions(
                    store,
                    &language_server_id.0,
                    &completions.into_iter().map(Into::into).collect::<Vec<_>>(),
                )?
                .map(|labels| {
                    labels
                        .into_iter()
                        .map(|label| label.map(Into::into))
                        .collect()
                })),
            Extension::V0_0_1(_) | Extension::V0_0_4(_) => Ok(Ok(Vec::new())),
        }
    }

    pub fn call_labels_for_symbols(
        &self,
        store: &mut Store<WasmState>,
        language_server_id: &LanguageServerName,
        symbols: Vec<latest::Symbol>,
    ) -> wasmtime::Result<Result<Vec<Option<CodeLabel>>, String>> {
        match self {
            Extension::V0_8_0(ext) => {
                ext.call_labels_for_symbols(store, &language_server_id.0, &symbols)
            }
            Extension::V0_6_0(ext) => Ok(ext
                .call_labels_for_symbols(
                    store,
                    &language_server_id.0,
                    &symbols.into_iter().map(Into::into).collect::<Vec<_>>(),
                )?
                .map(|labels| {
                    labels
                        .into_iter()
                        .map(|label| label.map(Into::into))
                        .collect()
                })),
            Extension::V0_5_0(ext) => Ok(ext
                .call_labels_for_symbols(
                    store,
                    &language_server_id.0,
                    &symbols.into_iter().map(Into::into).collect::<Vec<_>>(),
                )?
                .map(|labels| {
                    labels
                        .into_iter()
                        .map(|label| label.map(Into::into))
                        .collect()
                })),
            Extension::V0_4_0(ext) => Ok(ext
                .call_labels_for_symbols(
                    store,
                    &language_server_id.0,
                    &symbols.into_iter().map(Into::into).collect::<Vec<_>>(),
                )?
                .map(|labels| {
                    labels
                        .into_iter()
                        .map(|label| label.map(Into::into))
                        .collect()
                })),
            Extension::V0_3_0(ext) => Ok(ext
                .call_labels_for_symbols(
                    store,
                    &language_server_id.0,
                    &symbols.into_iter().map(Into::into).collect::<Vec<_>>(),
                )?
                .map(|labels| {
                    labels
                        .into_iter()
                        .map(|label| label.map(Into::into))
                        .collect()
                })),
            Extension::V0_2_0(ext) => Ok(ext
                .call_labels_for_symbols(
                    store,
                    &language_server_id.0,
                    &symbols.into_iter().map(Into::into).collect::<Vec<_>>(),
                )?
                .map(|labels| {
                    labels
                        .into_iter()
                        .map(|label| label.map(Into::into))
                        .collect()
                })),
            Extension::V0_1_0(ext) => Ok(ext
                .call_labels_for_symbols(
                    store,
                    &language_server_id.0,
                    &symbols.into_iter().map(Into::into).collect::<Vec<_>>(),
                )?
                .map(|labels| {
                    labels
                        .into_iter()
                        .map(|label| label.map(Into::into))
                        .collect()
                })),
            Extension::V0_0_6(ext) => Ok(ext
                .call_labels_for_symbols(
                    store,
                    &language_server_id.0,
                    &symbols.into_iter().map(Into::into).collect::<Vec<_>>(),
                )?
                .map(|labels| {
                    labels
                        .into_iter()
                        .map(|label| label.map(Into::into))
                        .collect()
                })),
            Extension::V0_0_1(_) | Extension::V0_0_4(_) => Ok(Ok(Vec::new())),
        }
    }

    pub fn call_complete_slash_command_argument(
        &self,
        store: &mut Store<WasmState>,
        command: &SlashCommand,
        args: &[String],
    ) -> wasmtime::Result<Result<Vec<SlashCommandArgumentCompletion>, String>> {
        match self {
            Extension::V0_8_0(ext) => {
                ext.call_complete_slash_command_argument(store, command, args)
            }
            Extension::V0_6_0(ext) => {
                ext.call_complete_slash_command_argument(store, command, args)
            }
            Extension::V0_5_0(ext) => {
                ext.call_complete_slash_command_argument(store, command, args)
            }
            Extension::V0_4_0(ext) => {
                ext.call_complete_slash_command_argument(store, command, args)
            }
            Extension::V0_3_0(ext) => {
                ext.call_complete_slash_command_argument(store, command, args)
            }
            Extension::V0_2_0(ext) => {
                ext.call_complete_slash_command_argument(store, command, args)
            }
            Extension::V0_1_0(ext) => {
                ext.call_complete_slash_command_argument(store, command, args)
            }
            Extension::V0_0_1(_) | Extension::V0_0_4(_) | Extension::V0_0_6(_) => Err(
                wasmtime::Error::msg("slash commands are not available prior to v0.1.0"),
            ),
        }
    }

    pub fn call_run_slash_command(
        &self,
        store: &mut Store<WasmState>,
        command: &SlashCommand,
        args: &[String],
        resource: Option<Resource<Arc<dyn WorktreeDelegate>>>,
    ) -> wasmtime::Result<Result<SlashCommandOutput, String>> {
        match self {
            Extension::V0_8_0(ext) => ext.call_run_slash_command(store, command, args, resource),
            Extension::V0_6_0(ext) => ext.call_run_slash_command(store, command, args, resource),
            Extension::V0_5_0(ext) => ext.call_run_slash_command(store, command, args, resource),
            Extension::V0_4_0(ext) => ext.call_run_slash_command(store, command, args, resource),
            Extension::V0_3_0(ext) => ext.call_run_slash_command(store, command, args, resource),
            Extension::V0_2_0(ext) => ext.call_run_slash_command(store, command, args, resource),
            Extension::V0_1_0(ext) => ext.call_run_slash_command(store, command, args, resource),
            Extension::V0_0_1(_) | Extension::V0_0_4(_) | Extension::V0_0_6(_) => Err(
                wasmtime::Error::msg("slash commands are not available prior to v0.1.0"),
            ),
        }
    }

    pub fn call_context_server_command(
        &self,
        store: &mut Store<WasmState>,
        context_server_id: Arc<str>,
        project: Resource<ExtensionProject>,
    ) -> wasmtime::Result<Result<Command, String>> {
        match self {
            Extension::V0_8_0(ext) => {
                ext.call_context_server_command(store, &context_server_id, project)
            }
            Extension::V0_6_0(ext) => {
                ext.call_context_server_command(store, &context_server_id, project)
            }
            Extension::V0_5_0(ext) => {
                ext.call_context_server_command(store, &context_server_id, project)
            }
            Extension::V0_4_0(ext) => {
                ext.call_context_server_command(store, &context_server_id, project)
            }
            Extension::V0_3_0(ext) => {
                ext.call_context_server_command(store, &context_server_id, project)
            }
            Extension::V0_2_0(ext) => Ok(ext
                .call_context_server_command(store, &context_server_id, project)?
                .map(Into::into)),
            Extension::V0_0_1(_)
            | Extension::V0_0_4(_)
            | Extension::V0_0_6(_)
            | Extension::V0_1_0(_) => Err(wasmtime::Error::msg(
                "`context_server_command` not available prior to v0.2.0",
            )),
        }
    }

    pub fn call_context_server_configuration(
        &self,
        store: &mut Store<WasmState>,
        context_server_id: Arc<str>,
        project: Resource<ExtensionProject>,
    ) -> wasmtime::Result<Result<Option<ContextServerConfiguration>, String>> {
        match self {
            Extension::V0_8_0(ext) => {
                ext.call_context_server_configuration(store, &context_server_id, project)
            }
            Extension::V0_6_0(ext) => {
                ext.call_context_server_configuration(store, &context_server_id, project)
            }
            Extension::V0_5_0(ext) => {
                ext.call_context_server_configuration(store, &context_server_id, project)
            }
            Extension::V0_0_1(_)
            | Extension::V0_0_4(_)
            | Extension::V0_0_6(_)
            | Extension::V0_1_0(_)
            | Extension::V0_2_0(_)
            | Extension::V0_3_0(_)
            | Extension::V0_4_0(_) => Err(wasmtime::Error::msg(
                "`context_server_configuration` not available prior to v0.5.0",
            )),
        }
    }

    pub fn call_suggest_docs_packages(
        &self,
        store: &mut Store<WasmState>,
        provider: &str,
    ) -> wasmtime::Result<Result<Vec<String>, String>> {
        match self {
            Extension::V0_8_0(ext) => ext.call_suggest_docs_packages(store, provider),
            Extension::V0_6_0(ext) => ext.call_suggest_docs_packages(store, provider),
            Extension::V0_5_0(ext) => ext.call_suggest_docs_packages(store, provider),
            Extension::V0_4_0(ext) => ext.call_suggest_docs_packages(store, provider),
            Extension::V0_3_0(ext) => ext.call_suggest_docs_packages(store, provider),
            Extension::V0_2_0(ext) => ext.call_suggest_docs_packages(store, provider),
            Extension::V0_1_0(ext) => ext.call_suggest_docs_packages(store, provider),
            Extension::V0_0_1(_) | Extension::V0_0_4(_) | Extension::V0_0_6(_) => Err(
                wasmtime::Error::msg("`suggest_docs_packages` not available prior to v0.1.0"),
            ),
        }
    }

    pub fn call_index_docs(
        &self,
        store: &mut Store<WasmState>,
        provider: &str,
        package_name: &str,
        kv_store: Resource<Arc<dyn KeyValueStoreDelegate>>,
    ) -> wasmtime::Result<Result<(), String>> {
        match self {
            Extension::V0_8_0(ext) => ext.call_index_docs(store, provider, package_name, kv_store),
            Extension::V0_6_0(ext) => ext.call_index_docs(store, provider, package_name, kv_store),
            Extension::V0_5_0(ext) => ext.call_index_docs(store, provider, package_name, kv_store),
            Extension::V0_4_0(ext) => ext.call_index_docs(store, provider, package_name, kv_store),
            Extension::V0_3_0(ext) => ext.call_index_docs(store, provider, package_name, kv_store),
            Extension::V0_2_0(ext) => ext.call_index_docs(store, provider, package_name, kv_store),
            Extension::V0_1_0(ext) => ext.call_index_docs(store, provider, package_name, kv_store),
            Extension::V0_0_1(_) | Extension::V0_0_4(_) | Extension::V0_0_6(_) => Err(
                wasmtime::Error::msg("`index_docs` not available prior to v0.1.0"),
            ),
        }
    }

    pub fn call_get_dap_binary(
        &self,
        store: &mut Store<WasmState>,
        adapter_name: &str,
        task: DebugTaskDefinition,
        user_installed_path: Option<&str>,
        resource: Resource<Arc<dyn WorktreeDelegate>>,
    ) -> wasmtime::Result<Result<DebugAdapterBinary, String>> {
        match self {
            Extension::V0_8_0(ext) => {
                ext.call_get_dap_binary(store, adapter_name, &task, user_installed_path, resource)
            }
            Extension::V0_6_0(ext) => Ok(ext
                .call_get_dap_binary(
                    store,
                    adapter_name,
                    &task.into(),
                    user_installed_path,
                    resource,
                )?
                .map(Into::into)),
            _ => Err(wasmtime::Error::msg(
                "`get_dap_binary` not available prior to v0.6.0",
            )),
        }
    }

    pub fn call_dap_request_kind(
        &self,
        store: &mut Store<WasmState>,
        adapter_name: &str,
        config: &str,
    ) -> wasmtime::Result<Result<StartDebuggingRequestArgumentsRequest, String>> {
        match self {
            Extension::V0_8_0(ext) => ext.call_dap_request_kind(store, adapter_name, config),
            Extension::V0_6_0(ext) => Ok(ext
                .call_dap_request_kind(store, adapter_name, config)?
                .map(Into::into)),
            _ => Err(wasmtime::Error::msg(
                "`dap_request_kind` not available prior to v0.6.0",
            )),
        }
    }

    pub fn call_dap_config_to_scenario(
        &self,
        store: &mut Store<WasmState>,
        config: DebugConfig,
    ) -> wasmtime::Result<Result<DebugScenario, String>> {
        match self {
            Extension::V0_8_0(ext) => ext.call_dap_config_to_scenario(store, &config),
            Extension::V0_6_0(ext) => Ok(ext
                .call_dap_config_to_scenario(store, &config.into())?
                .map(Into::into)),
            _ => Err(wasmtime::Error::msg(
                "`dap_config_to_scenario` not available prior to v0.6.0",
            )),
        }
    }

    pub fn call_dap_locator_create_scenario(
        &self,
        store: &mut Store<WasmState>,
        locator_name: &str,
        build_config_template: latest::dap::TaskTemplate,
        resolved_label: &str,
        debug_adapter_name: &str,
    ) -> wasmtime::Result<Option<DebugScenario>> {
        match self {
            Extension::V0_8_0(ext) => ext.call_dap_locator_create_scenario(
                store,
                locator_name,
                &build_config_template,
                resolved_label,
                debug_adapter_name,
            ),
            Extension::V0_6_0(ext) => Ok(ext
                .call_dap_locator_create_scenario(
                    store,
                    locator_name,
                    &build_config_template.into(),
                    resolved_label,
                    debug_adapter_name,
                )?
                .map(Into::into)),
            _ => Err(wasmtime::Error::msg(
                "`dap_locator_create_scenario` not available prior to v0.6.0",
            )),
        }
    }

    pub fn call_run_dap_locator(
        &self,
        store: &mut Store<WasmState>,
        locator_name: &str,
        resolved_build_task: latest::dap::TaskTemplate,
    ) -> wasmtime::Result<Result<DebugRequest, String>> {
        match self {
            Extension::V0_8_0(ext) => {
                ext.call_run_dap_locator(store, locator_name, &resolved_build_task)
            }
            Extension::V0_6_0(ext) => Ok(ext
                .call_run_dap_locator(store, locator_name, &resolved_build_task.into())?
                .map(Into::into)),
            _ => Err(wasmtime::Error::msg(
                "`run_dap_locator` not available prior to v0.6.0",
            )),
        }
    }
}

trait ToWasmtimeResult<T> {
    fn to_wasmtime_result(self) -> wasmtime::Result<Result<T, String>>;
}

impl<T> ToWasmtimeResult<T> for Result<T> {
    fn to_wasmtime_result(self) -> wasmtime::Result<Result<T, String>> {
        Ok(self.map_err(|error| format!("{error:?}")))
    }
}

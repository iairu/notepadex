//! The models on offer, all under the Apache 2.0 license, as converted to
//! ONNX by the onnx-community on Hugging Face.

use nex_models::{file, File, Package};
use std::path::Path;

pub use nex_models::Stop;

pub struct ModelInfo {
    pub title: &'static str,
    pub note: &'static str,
    package: Package,
}

impl std::ops::Deref for ModelInfo {
    type Target = Package;

    fn deref(&self) -> &Package {
        &self.package
    }
}

const MODEL: &str = "model.onnx";
const TOKENIZER: &str = "tokenizer.json";
/// Both models that complete share it.
const QWEN_WORDS: File = file(
    TOKENIZER,
    TOKENIZER,
    11_421_896,
    "9c5ae00e602b8860cbd784ba82a8aa14e8feecec692e7076590d014d7b7fdafa",
);

/// The models that complete code: Qwen2.5-Coder, by Alibaba Cloud. In 4
/// bits; the 8-bit files are smaller, but write much worse code.
pub static COMPLETE: &[ModelInfo] = &[
    ModelInfo {
        title: "Qwen2.5-Coder 0.5B",
        note: "Quick. Good for finishing a line. Needs about 1 GB of memory.",
        package: Package {
            id: "qwen2.5-coder-0.5b",
            repository: "onnx-community/Qwen2.5-Coder-0.5B-Instruct",
            revision: "604bb1988ff789d5024d589c63cf9ae81c0c8ab5",
            files: &[
                file(
                    MODEL,
                    "onnx/model_q4.onnx",
                    862_087_110,
                    "2df7ea9739c3c26bd9d2cad0815768a5a0a985d4b5548b7de80c5e85e9a97b47",
                ),
                QWEN_WORDS,
            ],
        },
    },
    ModelInfo {
        title: "Qwen2.5-Coder 1.5B",
        note: "Better code, two to three times slower. Needs about 2.2 GB of memory.",
        package: Package {
            id: "qwen2.5-coder-1.5b",
            repository: "onnx-community/Qwen2.5-Coder-1.5B-Instruct",
            revision: "774cc908b6c2be23bc4e8d4e401e4f8b8fba7daf",
            files: &[
                file(
                    MODEL,
                    "onnx/model_q4.onnx",
                    1_915_754_790,
                    "3be13b6b30c1c152bd36e5a886a36800d404f56494c74e2fdf1d634d175372e1",
                ),
                QWEN_WORDS,
            ],
        },
    },
];

/// The model of Search by Meaning, by IBM.
pub static SEARCH: ModelInfo = ModelInfo {
    title: "Granite Embedding 97M",
    note: "Finds code and notes in many languages.",
    package: Package {
        id: "granite-embedding-97m",
        repository: "onnx-community/granite-embedding-97m-multilingual-r2-ONNX",
        revision: "536a9f241cb3f02a9c5995a1e708c784bd274859",
        files: &[
            file(
                MODEL,
                "onnx/model_int8.onnx",
                97_858_099,
                "704c1ebca5fbb7cd83ced41827658ac4c9990c64f7f2874d22b78044e5022e22",
            ),
            file(
                TOKENIZER,
                TOKENIZER,
                25_301_671,
                "51947676cae1f991fa51c6b9a24e14ee5460e5f0b9f692f13bb3159829d1592a",
            ),
        ],
    },
};

/// The completion model of the settings' `id`.
pub fn completes(id: &str) -> Option<&'static ModelInfo> {
    COMPLETE.iter().find(|m| m.id == id)
}

impl ModelInfo {
    /// Its two files in the folder of the models, when they are there.
    pub(crate) fn files_in(
        &self,
        models: &Path,
    ) -> Result<(std::path::PathBuf, std::path::PathBuf), String> {
        if !self.ready(models) {
            return Err(format!(
                "The built-in model {} is not on this computer.",
                self.title
            ));
        }
        let folder = self.folder(models);
        Ok((folder.join(MODEL), folder.join(TOKENIZER)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_models_are_told_apart() {
        for m in COMPLETE {
            assert!(std::ptr::eq(completes(m.id).unwrap(), m));
        }
        assert!(completes(SEARCH.id).is_none());
        for m in COMPLETE.iter().chain([&SEARCH]) {
            assert!(m.is_whole());
            assert_eq!(m.files.len(), 2);
        }
    }

    #[test]
    fn a_model_that_is_not_there_is_an_error() {
        let none = Path::new("/nowhere/at/all");
        let e = crate::complete::Completer::load(&COMPLETE[0], none).err();
        assert!(e.unwrap().contains("not on this computer"));
        let e = crate::search::Embedder::load(none).err();
        assert!(e.unwrap().contains("not on this computer"));
    }
}

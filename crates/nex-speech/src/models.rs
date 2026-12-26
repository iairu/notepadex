//! The speech models on offer, and downloading them: Whisper, trained and
//! published by OpenAI (Apache 2.0 and MIT), as converted to ONNX by the
//! onnx-community on Hugging Face. Each file is pinned to a revision and
//! checked (nex-models).

use nex_models::{file, File, Package};
use std::path::Path;

pub use nex_models::Stop;

pub struct ModelInfo {
    pub title: &'static str,
    pub note: &'static str,
    /// Whether it can write English for another language.
    pub translates: bool,
    package: Package,
}

impl std::ops::Deref for ModelInfo {
    type Target = Package;

    fn deref(&self) -> &Package {
        &self.package
    }
}

const ENCODER: &str = "encoder.onnx";
const DECODER: &str = "decoder.onnx";
const TOKENIZER: &str = "tokenizer.json";
const GENERATION: &str = "generation_config.json";

const ENCODER_PATH: &str = "onnx/encoder_model_int8.onnx";
const DECODER_PATH: &str = "onnx/decoder_model_merged_int8.onnx";
/// The three smaller models share it.
const WORDS: File = file(
    TOKENIZER,
    TOKENIZER,
    2_480_466,
    "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566",
);

pub static MODELS: &[ModelInfo] = &[
    ModelInfo {
        title: "Tiny",
        note: "For slow computers. Best in English.",
        translates: true,
        package: Package {
        id: "tiny",
        repository: "onnx-community/whisper-tiny",
        revision: "ff4177021cc41f7db950912b73ea4fdf7d01d8e7",
        files: &[
            file(
                ENCODER,
                ENCODER_PATH,
                10_124_977,
                "03ff3c99ce804f79a42afd6212c9492eb75e55625926de66f8fc192e9567d336",
            ),
            file(
                DECODER,
                DECODER_PATH,
                30_719_241,
                "25e807a962b6349356d0ea5d0dfe530b7e5bf0e2a484aeca0359d03143faddd3",
            ),
            WORDS,
            file(
                GENERATION,
                GENERATION,
                3_772,
                "f5c67e5a4f7102f8cb4d058bc95da276bbc19eeec997267c3bb0f25ef68facd1",
            ),
        ],
        },
    },
    ModelInfo {
        title: "Base",
        note: "Quick. Good in English and other widely spoken languages.",
        translates: true,
        package: Package {
        id: "base",
        repository: "onnx-community/whisper-base",
        revision: "27a07b4b52b3a4c5886134bb4320e93e1a4bbc7c",
        files: &[
            file(
                ENCODER,
                ENCODER_PATH,
                23_201_297,
                "ca6177401f86a2c6b4dc5f7fc02fbca680678906bd0c22f6d89f0b80f124253f",
            ),
            file(
                DECODER,
                DECODER_PATH,
                53_693_315,
                "fa3ef9902734ce5ae6f9ef2bdb2ba9a6c4b5785b09f4f420ce036573dc9d090b",
            ),
            WORDS,
            file(
                GENERATION,
                GENERATION,
                3_832,
                "61070cf8de25b1e9256e8e102ded49d8d24a8369ed36ef84fdf21549e68125a0",
            ),
        ],
        },
    },
    ModelInfo {
        title: "Small",
        note: "More accurate, about three times slower than Base. Good in most languages.",
        translates: true,
        package: Package {
        id: "small",
        repository: "onnx-community/whisper-small",
        revision: "36050c46d777d46dc4b5f43f6d90574fc38f8732",
        files: &[
            file(
                ENCODER,
                ENCODER_PATH,
                92_326_127,
                "2601c9eb2d345c5916d4576d36f663a7c96589740fb2273828c48c3fc2c7db75",
            ),
            file(
                DECODER,
                DECODER_PATH,
                156_750_845,
                "ec07c3cbb64172c39791e26ee870a65ac22b458c36722bfe2776b3dbf741e0c9",
            ),
            WORDS,
            file(
                GENERATION,
                GENERATION,
                3_893,
                "f538b28220c6a6d6f1af1458d4141cacb4ef4963df3de98a19490440c412ddf0",
            ),
        ],
        },
    },
    ModelInfo {
        title: "Large v3 Turbo",
        note: "The most accurate in every language. Slow, and needs 2 GB of memory: best for audio files.",
        translates: false,
        package: Package {
        id: "large-v3-turbo",
        repository: "onnx-community/whisper-large-v3-turbo",
        revision: "360ebcde2559d60bb474678be3c1de9ef347d01a",
        files: &[
            file(
                ENCODER,
                ENCODER_PATH,
                644_822_094,
                "e44c0d5cfcc6ad283011602a738fa28dfa1ad7f7540c9503205479072a9cc1ef",
            ),
            file(
                DECODER,
                DECODER_PATH,
                439_936_716,
                "61481bd3be3a445d5a4b9070e8f8b2c6cc4fbbbbdc9f0e7ed048a132b8b84e0d",
            ),
            file(
                TOKENIZER,
                TOKENIZER,
                2_480_617,
                "6d8cbd7cd0d8d5815e478dac67b85a26bbe77c1f5e0c6d76d1ce2abc0e5f21ca",
            ),
            file(
                GENERATION,
                GENERATION,
                3_897,
                "16f95291d2f47c944d3c2b19390bba7965666555c1ea2a0bdc850d1fab45612f",
            ),
        ],
        },
    },
];

/// The model of the settings' `id`.
pub fn find(id: &str) -> Option<&'static ModelInfo> {
    MODELS.iter().find(|m| m.id == id)
}

impl ModelInfo {
    pub fn load(&self, models: &Path) -> Result<crate::whisper::Whisper, String> {
        let at = |name: &str| self.folder(models).join(name);
        crate::whisper::Whisper::load(&at(ENCODER), &at(DECODER), &at(TOKENIZER), &at(GENERATION))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_models_are_told_apart() {
        for m in MODELS {
            assert!(std::ptr::eq(find(m.id).unwrap(), m));
            assert!(m.is_whole());
        }
        assert!(find("huge").is_none());
    }
}

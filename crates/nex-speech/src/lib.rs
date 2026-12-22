//! Speech to text on this computer: the engine of NotepadEX's voice
//! dictation, without its interface.
//!
//! - [`models`] are the Whisper models on offer, and downloads them.
//! - [`whisper`] runs one: sound in, text with times out. [`mel`] and
//!   [`vocab`] are what it hears and the words it writes.
//! - [`microphone`] and [`audio`] are where the sound comes from: a
//!   microphone, or a file. [`resample`] brings it to 16 kHz.
//! - [`listen`] cuts what the microphone hears into utterances.
//! - [`spoken`] writes "comma" as a comma and hears "undo that".
//! - [`write`](mod@write) makes documents and subtitles of transcripts.
//!
//! No sound and no text leaves the computer: the only thing fetched is the
//! model.

pub mod audio;
pub mod languages;
pub mod listen;
pub mod mel;
pub mod microphone;
pub mod models;
pub mod resample;
pub mod spoken;
pub mod vocab;
pub mod whisper;
pub mod write;

/// The samples a second of the sound the models hear.
pub const SAMPLE_RATE: u32 = 16_000;

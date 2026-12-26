//! A copy of the app that notes which of its functions run: each sets a
//! byte of a second memory, exported as `nex:used`, when it starts. The
//! build runs it in a browser (website/parts-profile.mjs) to see what the
//! app needs to start.

use crate::module::Module;
use crate::Result;
use std::convert::Infallible;
use wasm_encoder::reencode::{utils, Error, Reencode};
use wasm_encoder::{
    CodeSection, ExportKind, ExportSection, Instruction, MemArg, MemorySection, MemoryType,
};

const PAGE: u64 = 65536;

struct Noting {
    functions: u64,
    next: u64,
}

impl Reencode for Noting {
    type Error = Infallible;

    fn parse_memory_section(
        &mut self,
        memories: &mut MemorySection,
        section: wasmparser::MemorySectionReader<'_>,
    ) -> std::result::Result<(), Error<Infallible>> {
        utils::parse_memory_section(self, memories, section)?;
        let pages = self.functions.div_ceil(PAGE).max(1);
        memories.memory(MemoryType {
            minimum: pages,
            maximum: Some(pages),
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        Ok(())
    }

    fn parse_export_section(
        &mut self,
        exports: &mut ExportSection,
        section: wasmparser::ExportSectionReader<'_>,
    ) -> std::result::Result<(), Error<Infallible>> {
        utils::parse_export_section(self, exports, section)?;
        exports.export("nex:used", ExportKind::Memory, 1);
        Ok(())
    }

    fn parse_function_body(
        &mut self,
        code: &mut CodeSection,
        body: wasmparser::FunctionBody<'_>,
    ) -> std::result::Result<(), Error<Infallible>> {
        let mut f = self.new_function_with_parsed_locals(&body)?;
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Store8(MemArg {
            offset: self.next,
            align: 0,
            target: wasm_encoder::MemArgTarget::Memory(1),
            ordering: None,
        }));
        self.next += 1;
        let mut reader = body.get_operators_reader()?;
        while !reader.eof() {
            f.instruction(&self.parse_instruction(&mut reader)?);
        }
        code.function(&f);
        Ok(())
    }
}

pub fn instrument(app: &[u8]) -> Result<Vec<u8>> {
    let functions = Module::read(app)?.bodies.len() as u64;
    let mut out = wasm_encoder::Module::new();
    Noting { functions, next: 0 }.parse_core_module(&mut out, wasmparser::Parser::new(0), app)?;
    Ok(out.finish())
}

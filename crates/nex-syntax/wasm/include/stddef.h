#ifndef NEX_WASM_STDDEF_H_
#define NEX_WASM_STDDEF_H_
// NotepadEX: <stddef.h> for the scanners of the grammars (wasm32, no libc)
#include <stdint.h>
#ifndef NULL
#define NULL ((void *)0)
#endif
#define offsetof(t, m) __builtin_offsetof(t, m)
#endif

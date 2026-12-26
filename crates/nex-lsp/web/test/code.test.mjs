// The code server (src/code.mjs) in each of its languages: what a document
// defines, and where a name of another file is defined.

import assert from "node:assert/strict";
import { test } from "node:test";
import { labels, outline, places, said, start } from "./worker.mjs";

/** Language, file, its text, the other file, its text, the outline, where the name at ¦ is. */
const LANGUAGES = [
  ["c", "a.c", "#include \"b.h\"\n#define MAX 3\nstruct point { int x; };\nstatic int count = 1;\nint main(int argc) { int n = ad¦d(1, 2); struct point p; return n; }\n", "b.h", "/* Adds. */\nint add(int a, int b);\ntypedef struct { int z; } box;\n", "MAX point(x) count main", "b.h:2"],
  ["cpp", "a.cpp", "namespace n {\nclass Shape : public Base {\npublic:\n  Shape();\n  virtual int area() const { return 1; }\n  int w = 0;\n};\n}\nint n::Shape::size() { ma¦ke(); return 1; }\n", "b.hpp", "template <class T> T make() { return T(); }\n", "n(Shape(Shape area w)) size", "b.hpp:1"],
  ["csharp", "a.cs", "namespace N;\npublic interface IShape { int Area(); }\npublic record Point(int X);\npublic class A : IShape {\n  private int total = 1;\n  public int Size { get; set; }\n  public A() { }\n  public int Area() { var x = new Bo¦x(); return x.Open(); }\n}\nenum Color { Red, Green }\n", "b.cs", "class Box { public int Open() => 1; }\n", "N IShape(Area) Point A(total Size A Area) Color(Red Green)", "b.cs:1"],
  ["java", "A.java", "package p;\npublic class A {\n  private int total = 1;\n  public A() {}\n  int area(int w) { return Bo¦x.open(w); }\n  enum Color { RED }\n  interface I { void go(); }\n}\n", "Box.java", "class Box { static int open(int a) { return a; } }\n", "A(total A area Color(RED) I(go))", "Box.java:1"],
  ["go", "a.go", "package main\n\nconst Max = 3\nvar count int\ntype Shape struct { W int }\ntype Sizer interface { Size() int }\nfunc (s *Shape) Size() int { n := ad¦d(1); return n }\n", "b.go", "package main\n\n// add adds.\nfunc add(a int) int { return a }\n", "Max count Shape(W) Sizer(Size) Size", "b.go:4"],
  ["rust", "a.rs", "mod inner {}\npub struct Shape { w: i32 }\nenum Color { Red }\ntrait Size { fn size(&self) -> i32; }\nimpl Size for Shape { fn size(&self) -> i32 { let n = ad¦d(1); n } }\nconst MAX: i32 = 3;\ntype T = i32;\nmacro_rules! m { () => {} }\n", "b.rs", "/// Adds.\npub fn add(a: i32) -> i32 { a }\n", "inner Shape(w) Color(Red) Size(size) size MAX T m", "b.rs:2"],
  ["kotlin", "a.kt", "package p\nclass Shape(val w: Int) {\n  val area = 1\n  fun size(): Int { val n = ad¦d(1); return n }\n}\nobject One\ninterface Sizer { fun go() }\nenum class Color { RED }\n", "b.kt", "fun add(a: Int): Int = a\n", "Shape(area size) One Sizer(go) Color(RED)", "b.kt:1"],
  ["scala", "a.scala", "package p\nclass Shape(w: Int) {\n  val area = 1\n  def size: Int = ad¦d(1)\n}\nobject One\ntrait Sizer { def go(): Unit }\n", "b.scala", "object B { def add(a: Int) = a }\n", "p Shape(area size) One Sizer(go)", "b.scala:1"],
  ["swift", "a.swift", "struct Shape {\n  var w: Int\n  func size() -> Int { let n = ad¦d(1); return n }\n}\nprotocol Sizer { func go() }\nenum Color { case red }\n", "b.swift", "func add(_ a: Int) -> Int { return a }\n", "Shape(w size) Sizer(go) Color(red)", "b.swift:1"],
  ["php", "a.php", "<?php\nnamespace N;\nconst MAX = 1;\nclass Shape {\n  const ONE = 1;\n  public int $w = 1;\n  function size(int $a) { $n = ad¦d(1); return $n; }\n}\ninterface Sizer { function go(); }\n", "b.php", "<?php\nfunction add($a) { return $a; }\n", "N MAX Shape(ONE $w size) Sizer(go)", "b.php:2"],
  ["ruby", "a.rb", "module M\n  class Shape\n    MAX = 1\n    def size(a)\n      n = ad¦d(1)\n    end\n    def self.make = 1\n  end\nend\n", "b.rb", "def add(a)\n  a\nend\n", "M(Shape(MAX size make))", "b.rb:1"],
  ["lua", "a.lua", "local M = {}\nlocal count = 1\nfunction M.size(a) local n = ad¦d(1) return n end\nlocal function own() end\nreturn M\n", "b.lua", "function add(a) return a end\n", "M count size own", "b.lua:1"],
  ["dart", "a.dart", "class Shape {\n  int w = 1;\n  int size(int a) { var n = ad¦d(1); return n; }\n}\nenum Color { red }\nmixin Sizer {}\n", "b.dart", "int add(int a) => a;\n", "Shape(w size) Color(red) Sizer", "b.dart:1"],
  ["elixir", "a.ex", "defmodule Shape do\n  def size(a) do\n    n = ad¦d(1)\n    n\n  end\n  defp own, do: 1\n  defmacro mac(x) when x > 1, do: x\nend\n", "b.ex", "defmodule B do\n  def add(a), do: a\nend\n", "Shape(size own mac)", "b.ex:2"],
  ["solidity", "a.sol", "contract Shape {\n  uint total;\n  event Made(uint a);\n  struct P { uint x; }\n  function size(uint a) public returns (uint) { return ad¦d(1); }\n}\n", "b.sol", "library L { function add(uint a) internal returns (uint) { return a; } }\n", "Shape(total Made P(x) size)", "b.sol:1"],
  ["r", "a.r", "count <- 1\nsize <- function(a) {\n  n <- ad¦d(1)\n  n\n}\n", "b.r", "add = function(a) a\n", "count size", "b.r:1"],
  ["terraform", "a.tf", "resource \"aws_instance\" \"web\" {\n  ami = var.im¦age\n}\nlocals {\n  one = 1\n}\noutput \"address\" { value = 1 }\n", "b.tf", "variable \"image\" {}\n", "web one address", "b.tf:1"],
  ["zig", "a.zig", "const std = @import(\"std\");\npub fn size(a: i32) i32 {\n    const n = ad¦d(1);\n    return n;\n}\nvar count: i32 = 1;\n", "b.zig", "pub fn add(a: i32) i32 { return a; }\n", "std size count", "b.zig:1"],
  ["bicep", "a.bicep", "param place string\nvar name = 'x'\nresource store 'Microsoft.Storage/storageAccounts@2021-02-01' = {\n  name: na¦me\n}\noutput id string = store.id\n", "b.bicep", "param other string\n", "place name store id", "a.bicep:2"],
  ["groovy", "a.groovy", "class Shape {\n  int w = 1\n  def size(int a) { def n = ad¦d(1); return n }\n}\n", "b.groovy", "class B { static int add(int a) { return a } }\n", "Shape(w size)", "b.groovy:1"],
  ["haskell", "a.hs", "module A where\ndata Shape = Box Int | Dot\nclass Sizer a where\n  go :: a -> Int\nsize :: Int -> Int\nsize a = ad¦d a\n", "b.hs", "module B where\nadd :: Int -> Int\nadd a = a\n", "Shape(Box Dot) Sizer(go) size size", "b.hs:2 b.hs:3"],
  ["odin", "a.odin", "package a\nShape :: struct { w: int }\nMAX :: 3\nsize :: proc(a: int) -> int { n := ad¦d(1); return n }\n", "b.odin", "package a\nadd :: proc(a: int) -> int { return a }\n", "Shape(w) MAX size", "b.odin:2"],
  ["powershell", "a.ps1", "function Get-Size($a) {\n  Ad¦d-One 1\n}\nclass Shape { [int]$w; [int] Size() { return 1 } }\nenum Color { Red }\n", "b.ps1", "function Add-One { param($a) $a }\n", "Get-Size Shape($w Size) Color(Red)", "b.ps1:1"],
  ["starlark", "a.bzl", "COUNT = 1\ndef size(a, b = 1):\n    n = ad¦d(1)\n    return n\n", "b.bzl", "def add(a):\n    return a\n", "COUNT size", "b.bzl:1"],
  ["sql", "a.sql", "-- create table no (x int);\nCREATE TABLE IF NOT EXISTS shop.orders (id int);\nSELECT * FROM cust¦omers;\n", "b.sql", "create view customers as select 1;\ncreate or replace function f() returns int as 'x';\n", "orders", "b.sql:1"],
  ["perl", "a.pl", "package Shape;\nour $count = 1;\nsub size {\n  my ($n) = ad¦d(1);\n}\n=pod\nsub no {}\n=cut\n", "b.pm", "sub add { return 1 }\n", "Shape $count size", "b.pm:1"],
  ["raku", "a.raku", "class Shape {\n  has $.w;\n  method size() { ad¦d-one(1) }\n}\n", "b.raku", "sub add-one($a) { $a }\n", "Shape($.w size)", "b.raku:1"],
  ["erlang", "a.erl", "-module(a).\n-record(shape, {w}).\nsize(A) ->\n  b:ad¦d(A).\n", "b.erl", "-module(b).\nadd(A) -> A.\n", "a shape size", "b.erl:2"],
  ["ocaml", "a.ml", "type shape = Box\nmodule M = struct\n  let size a = ad¦d a\nend\nlet count = 1\n", "b.ml", "let add a = a\n", "shape M(size) count", "b.ml:1"],
  ["fsharp", "a.fs", "module A\ntype Shape() =\n  member this.Size(a) = ad¦d a\nlet count = 1\n", "b.fs", "let add a = a\n", "A Shape(Size) count", "b.fs:1"],
  ["nim", "a.nim", "type\n  Shape = object\nproc size*(a: int): int =\n  let n = ad¦d(1)\n  n\n", "b.nim", "proc add*(a: int): int = a\n", "Shape size", "b.nim:1"],
  ["latex", "a.tex", "\\section{Start}\n\\label{sec:start}\nSee \\ref{sec:e¦nd}. % \\label{no}\n\\newcommand{\\mine}{x}\n", "b.tex", "\\label{sec:end}\n", "Start sec:start \\mine", "b.tex:1"],
  ["gdscript", "a.gd", "class_name Shape\nsignal made\n@export var w: int = 1\nfunc size(a):\n\tvar n = ad¦d(1)\n\treturn n\n", "b.gd", "static func add(a):\n\treturn a\n", "Shape made w size", "b.gd:1"],
  ["fortran", "a.f90", "module shapes\ncontains\nfunction size(a)\n  integer :: n\n  call Ad¦d(n)\nend function size\nend module shapes\n", "b.f90", "subroutine add(a)\nend subroutine add\n", "shapes size", "b.f90:1"],
  ["d", "a.d", "module a;\nclass Shape {\n    int w;\n    int size(int a) { return ad¦d(1); }\n}\n", "b.d", "int add(int a) { return a; }\n", "a Shape(w size)", "b.d:1"],
  ["objective-cpp", "a.m", "#import \"b.h\"\n@implementation Shape\n- (int)size:(int)a {\n  return ad¦d(1);\n}\n@end\n", "b.h", "@interface Shape\n@property (nonatomic) int w;\n@end\nstatic int add(int a) { return a; }\n", "Shape size", "b.h:4"],
  ["cmake", "CMakeLists.txt", "set(COUNT 1)\nfunction(size a)\nendfunction()\nad¦d_one(x)\n", "b.cmake", "macro(add_one a)\nendmacro()\n", "COUNT size", "b.cmake:1"],
  ["makefile", "Makefile", "OUT := x\nall: bui¦ld\n\t@echo hi\n", "b.mk", "build: all\n\tcc\n", "OUT all", "b.mk:1"],
  ["asm", "a.asm", "main:\n  call ad¦d ; no:\n  ret\ncount equ 1\n", "b.asm", "add:\n  ret\n", "main count", "b.asm:1"],
  ["mmixal", "a.mms", "Main LDA $255,Te¦xt\nText BYTE \"Hi\"\n", "b.mms", "", "Main Text", "a.mms:2"],
  ["vhdl", "a.vhd", "entity shape is\nend shape;\narchitecture rtl of shape is\n  signal w : integer;\nbegin\n  w <= ad¦d(1);\nend rtl;\n", "b.vhd", "function add(a : integer) return integer is\n", "shape rtl(w)", "b.vhd:1"],
  ["verilog", "a.v", "module shape(input a);\n  wire [3:0] w;\n  ad¦der x(a);\nendmodule\n", "b.v", "module adder(input a);\nendmodule\n", "shape(w)", "b.v:1"],
  ["ada", "a.adb", "procedure Main is\n   Count : Integer := 1;\nbegin\n   Ad¦d (Count);\nend Main;\n", "b.adb", "procedure add (A : Integer) is\n", "Main", "b.adb:1"],
  ["pascal", "a.pas", "program Main;\ntype\n  TShape = class\n    w: Integer;\n  end;\nprocedure Size(a: Integer);\nbegin\n  Ad¦d(1);\nend;\n", "b.pas", "unit b;\nfunction Add(a: Integer): Integer;\n", "Main(TShape(w)) Size", "b.pas:2"],
  ["matlab", "a.m", "function y = size1(a)\n  y = ad¦d(a); % no = 1\nend\n", "b.m", "function add(a)\nend\n", "size1", "b.m:1"],
  ["coffeescript", "a.coffee", "class Shape\n  size: (a) ->\n    ad¦d 1\ncount = 1\n", "b.coffee", "add = (a) -> a\n", "Shape(size) count", "b.coffee:1"],
  ["forth", "a.fth", ": size ( a -- b ) ad¦d ;\nvariable count\n", "b.fth", ": add + ;\n", "size count", "b.fth:1"],
  ["scheme", "a.scm", "(define (size a)\n  (add-o¦ne a))\n(define count 1)\n", "b.scm", "(define (add-one a) a)\n", "size count", "b.scm:1"],
  ["commonlisp", "a.lisp", "(defclass shape () ())\n(defun size (a)\n  (add-o¦ne a))\n(defvar *count* 1)\n", "b.lisp", "(defun add-one (a) a)\n", "shape size *count*", "b.lisp:1"],
  ["clojure", "a.clj", "(ns app.a)\n(defn size [a]\n  (add-o¦ne a))\n(def ^:private total 1)\n", "b.clj", "(defn add-one [a] a)\n", "app.a size total", "b.clj:1"],
  ["cobol", "a.cbl", "       IDENTIFICATION DIVISION.\n       PROGRAM-ID. SHAPE.\n       PROCEDURE DIVISION.\n       MAIN-PART.\n           PERFORM ADD-¦ONE.\n       ADD-ONE.\n           STOP RUN.\n", "b.cbl", "", undefined, "a.cbl:6"],
  ["typst", "a.typ", "= Start\n#let size(a) = ad¦d(a)\nText <here>\n", "b.typ", "#let add(a) = a\n", undefined, "b.typ:1"],
  ["gleam", "a.gleam", "pub type Shape {\n  Box\n}\npub fn size(a) {\n  let n = ad¦d(1)\n  n\n}\n", "b.gleam", "pub fn add(a) { a }\n", "Shape size", "b.gleam:1"],
  ["nix", "a.nix", "{\n  size = a: ad¦d a;\n}\n", "b.nix", "{\n  add = a: a;\n}\n", "size", "b.nix:2"],
  ["fish", "a.fish", "function size\n  add-o¦ne\nend\nset -g count 1\n", "b.fish", "function add-one\nend\n", "size count", "b.fish:1"],
  ["proto", "a.proto", "syntax = \"proto3\";\nmessage Shape {\n  int32 w = 1;\n  Bo¦x box = 2;\n}\nservice S { }\n", "b.proto", "message Box {}\n", "Shape(w box) S", "b.proto:1"],
  ["restructuredtext", "a.rst", "Start\n=====\n\nSee :ref:`en¦d`.\n", "b.rst", ".. _end:\n\nEnd\n---\n", "Start", "b.rst:1 b.rst:3"],
  ["julia", "a.jl", "module A\nstruct Shape\n  w\nend\nfunction size1(a)\n  n = ad¦d!(1)\nend\nend\n", "b.jl", "add!(a) = a\n", "A Shape size1", "b.jl:1"],
  ["glsl", "a.frag", "uniform vec3 color;\nstruct Shape { float w; };\nvoid main() { float n = ad¦d(1.0); }\n", "b.glsl", "float add(float a) { return a; }\n", "color Shape main", "b.glsl:1"],
  ["wgsl", "a.wgsl", "struct Shape { w: f32 }\n@group(0) @binding(0) var<uniform> u: Shape;\nfn size(a: f32) -> f32 { return ad¦d(a); }\n", "b.wgsl", "fn add(a: f32) -> f32 { return a; }\n", "Shape u size", "b.wgsl:1"],
];

for (const [language, file, text, other, more, symbols, defined] of LANGUAGES) {
  test(`${language}: what is defined where`, async () => {
    const s = await start("code", { file, language, files: { [file]: text, [other]: more } });
    try {
      const got = { symbols: outline(await s.ask("documentSymbol")), defined: places(await s.ask("definition")).join(" "), warnings: s.warnings };
      assert.deepEqual(got, { symbols: symbols ?? got.symbols, defined, warnings: [] });
      assert.ok(said(await s.ask("hover")));
      // where it is defined, and where it is used
      const uses = places(await s.ask("references", { context: { includeDeclaration: true } }));
      assert.ok(uses.length >= 2 && uses.includes(defined.split(" ")[0]), uses.join());
      assert.ok((await s.ask("completion")).items.length);
    } finally {
      s.stop();
    }
  });
}

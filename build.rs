//! Compiles the shaders and packs them into files, of which the game contains the first one.

use std::{collections::HashMap, env, fs, path::PathBuf, process::Command};

#[path = "src/shaders.rs"]
mod shaders;
use shaders::{Coder, Model, SHADERS, Shaders};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let glslc = env::var_os("GLSLC").unwrap_or_else(|| "glslc".into());
    // The game has no mode that needs the last one, which is therefore packed separately.
    let names = SHADERS.into_iter().chain(["inspect.comp"]);
    let compile = |name| {
        let output = out.join(format!("{name}.spv"));
        let status = Command::new(&glslc)
            .args(["-O", "--target-env=vulkan1.3", "-I", "shaders", "-o"])
            .arg(&output)
            .arg(format!("shaders/{name}"))
            .status()
            .expect("glslc is required to compile Vulkan shaders");
        assert!(status.success(), "glslc failed for {name}");
        words(&fs::read(output).unwrap())
    };
    let mut modules: Vec<_> = names.clone().map(compile).collect();
    let first_own = number_ids(&mut modules);
    // As the game has them, by which `examples/headless/count.rs` finds out their names.
    for (name, module) in names.zip(&modules) {
        let bytes: Vec<u8> = (module.iter())
            .flat_map(|word| word.to_le_bytes())
            .collect();
        fs::write(out.join(format!("{name}.spv")), bytes).unwrap();
    }
    let (game, inspect) = modules.split_at(SHADERS.len());
    let packed = pack([game, inspect], first_own);
    let mut unpacked = Shaders::new(&packed[0]);
    for (name, module) in SHADERS.iter().zip(game) {
        assert!(unpacked.words(name) == module, "{name} is not packed right");
    }
    let is_right = unpacked.another(&packed[1]) == inspect[0];
    assert!(is_right, "inspect.comp is not packed right");
    for (name, part) in ["shaders", "inspect"].iter().zip(packed) {
        fs::write(out.join(name), part).unwrap();
    }
    for path in ["shaders", "build.rs", "src/shaders.rs"] {
        println!("cargo:rerun-if-changed={path}");
    }
    println!("cargo:rerun-if-env-changed=GLSLC");
    // Places in the binary that hold an address take a bit each instead of 24 bytes.
    println!("cargo:rustc-link-arg-bins=-Wl,-z,pack-relative-relocs");
}

fn words(bytes: &[u8]) -> Vec<u32> {
    let (words, rest) = bytes.as_chunks::<4>();
    assert!(rest.is_empty(), "a shader is made of whole words");
    words.iter().map(|word| u32::from_le_bytes(*word)).collect()
}

/// The words of a module before its instructions, of which this one says how many ids there are.
const HEADER: usize = 5;
const BOUND: usize = 3;
const FUNCTION: u32 = 54;

/// The instructions of a module as ranges of its words, with their opcodes. O(instructions).
fn instructions(module: &[u32]) -> Vec<(u32, std::ops::Range<usize>)> {
    let mut found = Vec::new();
    let mut start = HEADER;
    while start < module.len() {
        let end = start + (module[start] >> 16) as usize;
        found.push((module[start] & 0xffff, start..end));
        start = end;
    }
    found
}

/// Gives the results of all modules new ids, by which code looks alike wherever it is, and returns
/// the first one that is not shared. What is declared for a whole module, such as a type or a
/// constant, gets the same id in every module that has it. Everything else is counted from there in
/// the order in which a module names it. O(words).
fn number_ids(modules: &mut [Vec<u32>]) -> u32 {
    // By their words without the result, and how many like that a module has had before.
    let mut shared = HashMap::new();
    let mut names: Vec<Vec<u32>> = Vec::new();
    for module in modules.iter() {
        let mut new = vec![0; module[BOUND] as usize];
        let mut copies = HashMap::new();
        for (opcode, range) in instructions(module) {
            if opcode == FUNCTION {
                break;
            }
            let Some(result) = declared(opcode) else {
                continue;
            };
            let mut declaration = module[range].to_vec();
            let old = std::mem::take(&mut declaration[result]);
            for index in ids(&declaration) {
                declaration[index] = new[declaration[index] as usize];
            }
            let copy: &mut u32 = copies.entry(declaration.clone()).or_default();
            *copy += 1;
            let id = shared.len() as u32 + 1;
            new[old as usize] = *shared.entry((declaration, *copy)).or_insert(id);
        }
        names.push(new);
    }
    let first_own = shared.len() as u32 + 1;
    for (module, mut new) in modules.iter_mut().zip(names) {
        let mut next = first_own;
        for (_, range) in instructions(module) {
            let instruction = &mut module[range];
            for index in ids(instruction) {
                let id = &mut new[instruction[index] as usize];
                if *id == 0 {
                    *id = next;
                    next += 1;
                }
                instruction[index] = *id;
            }
        }
        module[BOUND] = next;
    }
    first_own
}

/// Which word of a declaration outside of functions is its result.
fn declared(opcode: u32) -> Option<usize> {
    match opcode {
        // Sets of instructions, and types.
        11 | 19..=33 => Some(1),
        // Constants and variables.
        1 | 41..=52 | 59 => Some(2),
        _ => None,
    }
}

/// Which words of an instruction are ids, by the
/// [specification](https://registry.khronos.org/SPIR-V/specs/unified1/SPIRV.html). O(words).
fn ids(instruction: &[u32]) -> Vec<usize> {
    let opcode = instruction[0] & 0xffff;
    let is_id = |index: usize| match opcode {
        // Text, versions, and what the module needs.
        2 | 4 | 10 | 14 | 17 | 330 => false,
        3 => index == 3,
        // Names, decorations, and types of numbers.
        5..=8 | 11 | 16 | 21 | 22 | 71 | 72 | 247 => index < 2,
        // Pointers.
        32 | 39 | 331 => index != 2,
        // Vectors, images, constants, and loops.
        23..=25 | 43 | 50 | 246 => index < 3,
        52 if !matches!(instruction[3], 79 | 81 | 82) => index != 3,
        54 | 59 => index != 3,
        // Memory, unless its access names a scope.
        61 if instruction.get(4).is_none_or(|access| access & 0x18 == 0) => index < 4,
        62 if instruction.get(3).is_none_or(|access| access & 0x18 == 0) => index < 3,
        // Parts of vectors and structures, and branches.
        81 | 250 => index < 4,
        79 | 82 => index < 5,
        // Functions of GLSL, writing images, and groups of invocations.
        12 | 68 | 99 | 342 | 349..=364 => index != 4,
        // Reading images.
        87 | 88 | 91 | 92 | 95 | 98 => index != 5,
        89 | 90 | 93 | 94 | 96 | 97 => index != 6,
        // The entry point, with a name in the middle that ends with a zero.
        15 => {
            let has_end = |word: &u32| word.to_le_bytes().contains(&0);
            let end = 3 + instruction[3..].iter().position(has_end).unwrap();
            index == 2 || index > end
        }
        // Cases, of which each has a number and a label.
        251 => index < 3 || index.is_multiple_of(2),
        0 | 1 | 19 | 20 | 26..=30 | 33 | 41 | 42 | 44 | 46 | 48 | 49 | 51 | 55..=57 | 60 => true,
        65..=67 | 69 | 70 | 77 | 78 | 80 | 83 | 84 | 86 | 100..=107 | 109..=122 | 124 => true,
        126..=152 | 154..=191 | 194..=205 | 207..=215 | 218..=221 | 224 | 225 => true,
        227..=242 | 245 | 248 | 249 | 252..=255 | 333..=341 | 343..=348 | 365 | 366 | 400 => true,
        _ => panic!(
            "`ids` in build.rs has to know which words of the instruction {instruction:?} are ids"
        ),
    };
    (1..instruction.len())
        .filter(|index| is_id(*index))
        .collect()
}

/// The bytes of each part. To unpack one, those before it are needed as well. O(words).
fn pack(parts: [&[Vec<u32>]; 2], first_own: u32) -> [Vec<u8>; 2] {
    let packer = || Packer {
        packed: Vec::new(),
        range: u32::MAX,
        start: 0,
    };
    let mut model = Model::new(packer(), first_own);
    parts.map(|modules| {
        for module in modules {
            model.shader(module);
        }
        let Packer {
            mut packed, start, ..
        } = std::mem::replace(&mut model.coder, packer());
        packed.extend(start.to_be_bytes());
        packed
    })
}
/// The end of the stream where bits go in.
struct Packer {
    packed: Vec<u8>,
    /// How long the part is that is left.
    range: u32,
    /// Where it begins, after the digits in `packed`.
    start: u32,
}
impl Coder for Packer {
    fn pass(&mut self, chance: u32, bit: bool) -> bool {
        let part = (self.range >> 16) * chance;
        if bit {
            self.range = part;
        } else {
            let (start, is_over) = self.start.overflowing_add(part);
            if is_over {
                // The digits before it go up by one, from the last one to one that is not the highest.
                for digit in self.packed.iter_mut().rev() {
                    *digit = digit.wrapping_add(1);
                    if *digit != 0 {
                        break;
                    }
                }
            }
            self.start = start;
            self.range -= part;
        }
        while self.range < 1 << 24 {
            self.packed.push((self.start >> 24) as u8);
            self.start <<= 8;
            self.range <<= 8;
        }
        bit
    }
}

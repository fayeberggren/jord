//! Reads compiled shaders: their instructions, types, constants, and blocks.

use jord::gpu::Result;
use std::collections::HashMap;

/// Numbers of the instructions that more than one part of this needs to know, as in the
/// [specification](https://registry.khronos.org/SPIR-V/specs/unified1/SPIRV.html).
pub mod code {
    pub const EXT_INST: u16 = 12;
    pub const ENTRY_POINT: u16 = 15;
    pub const TYPE_BOOL: u16 = 20;
    pub const TYPE_INT: u16 = 21;
    pub const TYPE_POINTER: u16 = 32;
    pub const CONSTANT: u16 = 43;
    pub const FUNCTION: u16 = 54;
    pub const VARIABLE: u16 = 59;
    pub const LOAD: u16 = 61;
    pub const STORE: u16 = 62;
    pub const ACCESS_CHAIN: u16 = 65;
    pub const PTR_ACCESS_CHAIN: u16 = 67;
    pub const DECORATE: u16 = 71;
    pub const CONVERT_U_TO_PTR: u16 = 120;
    pub const I_ADD: u16 = 128;
    pub const SELECT: u16 = 169;
    pub const U_LESS_THAN: u16 = 176;
    pub const ATOMIC_I_ADD: u16 = 234;
    pub const PHI: u16 = 245;
    pub const LOOP_MERGE: u16 = 246;
    pub const SELECTION_MERGE: u16 = 247;
    pub const LABEL: u16 = 248;
    pub const BRANCH: u16 = 249;
    pub const BRANCH_CONDITIONAL: u16 = 250;
    pub const SWITCH: u16 = 251;
    pub const RETURN: u16 = 253;
    pub const UNREACHABLE: u16 = 255;
}

/// Where a pointer leads to.
pub mod class {
    pub const UNIFORM_CONSTANT: u32 = 0;
    pub const INPUT: u32 = 1;
    pub const UNIFORM: u32 = 2;
    pub const WORKGROUP: u32 = 4;
    pub const PRIVATE: u32 = 6;
    pub const FUNCTION: u32 = 7;
    pub const PUSH_CONSTANT: u32 = 9;
    pub const STORAGE_BUFFER: u32 = 12;
    pub const PHYSICAL_STORAGE_BUFFER: u32 = 5349;
}

#[derive(Clone, Copy)]
pub struct Instruction<'a> {
    pub code: u16,
    /// The type of the result, or 0.
    pub of: u32,
    /// The result, or 0.
    pub result: u32,
    /// What follows the result.
    pub operands: &'a [u32],
    pub words: &'a [u32],
}
impl<'a> Instruction<'a> {
    fn new(words: &'a [u32]) -> Self {
        let code = words[0] as u16;
        let (of, result, from) = match code {
            // Names, decorations, modes, and forward declarations.
            0 | 3..=6 | 8 | 10 | 14..=17 | 39 | 71..=76 | 317 | 332 => (0, 0, 1),
            // Stores, writes, barriers, and ends of blocks and functions.
            56 | 62..=64 | 99 | 224 | 225 | 228 | 246 | 247 | 249..=255 | 4416 => (0, 0, 1),
            // Strings, imports, types, and labels.
            7 | 11 | 19..=38 | 248 => (0, words[1], 2),
            _ => (words[1], words[2], 3),
        };
        Self {
            code,
            of,
            result,
            operands: &words[from..],
            words,
        }
    }

    /// The operands that are values or pointers, and not numbers that say how to use them.
    pub fn values(&self) -> impl Iterator<Item = u32> + use<'a> {
        let (first, second) = match self.code {
            // What is extracted, and loads.
            81 | code::LOAD => (0..1, 0..0),
            // Two vectors that are shuffled, what is inserted, stores, and reads of texels.
            79 | 82 | 95 | 98 | code::STORE => (0..2, 0..0),
            99 => (0..3, 0..0),
            // Samples have a mask of what follows.
            87 | 88 => (0..2, 3..usize::MAX),
            96 => (0..3, 4..usize::MAX),
            // The set of instructions and the number of one.
            code::EXT_INST => (2..usize::MAX, 0..0),
            // A scope and how the invocations work together.
            342 | 349..=364 => (2..usize::MAX, 0..0),
            code::VARIABLE | code::FUNCTION | code::SELECTION_MERGE | code::LOOP_MERGE => {
                (0..0, 0..0)
            }
            code::SWITCH | code::BRANCH_CONDITIONAL => (0..1, 0..0),
            _ => (0..usize::MAX, 0..0),
        };
        let operands = self.operands;
        let part = move |range: std::ops::Range<usize>| {
            let end = range.end.min(operands.len());
            operands[range.start.min(end)..end].iter().copied()
        };
        part(first).chain(part(second))
    }

    pub fn ends_block(&self) -> bool {
        matches!(self.code, code::BRANCH..=code::UNREACHABLE | 4416)
    }
}

pub enum Type {
    Bool,
    /// So many bits.
    Number(u32),
    /// So many of a type: a vector, a matrix, or an array.
    Many(u32, u32),
    Struct(Vec<u32>),
    Pointer {
        class: u32,
        to: u32,
    },
    /// Images, samplers, functions, and arrays without an end.
    Other,
}

pub struct Block {
    /// Its instructions, from its label on.
    pub instructions: std::ops::Range<usize>,
    pub successors: Vec<usize>,
    /// If it starts a loop, the block after that.
    pub after_loop: Option<usize>,
}

pub struct Module<'a> {
    pub instructions: Vec<Instruction<'a>>,
    /// The first instruction of the one function that there is.
    pub function: usize,
    /// The blocks of it.
    pub blocks: Vec<Block>,
    types: HashMap<u32, Type>,
    /// The type of every value.
    types_of: HashMap<u32, u32>,
    /// What does not change while the shader runs, with its number if it is a single one.
    constants: HashMap<u32, Option<u64>>,
    /// The variables that the graphics card fills, and with what.
    pub inputs: HashMap<u32, u32>,
}
impl<'a> Module<'a> {
    /// O(words).
    pub fn new(words: &'a [u32]) -> Result<Self> {
        if words.len() < 5 || words[0] != 0x0723_0203 {
            return Err("This is no compiled shader".into());
        }
        let mut instructions = Vec::new();
        let mut rest = &words[5..];
        while let Some(first) = rest.first() {
            let (words, next) = rest.split_at((first >> 16).max(1) as usize);
            instructions.push(Instruction::new(words));
            rest = next;
        }
        let is_function = |instruction: &Instruction| instruction.code == code::FUNCTION;
        let function = (instructions.iter().position(is_function)).ok_or("There is no function")?;
        if instructions[function + 1..].iter().any(is_function) {
            return Err("Work in functions that are called is not known yet".into());
        }
        let mut module = Self {
            blocks: blocks(&instructions, function),
            instructions,
            function,
            types: HashMap::new(),
            types_of: HashMap::new(),
            constants: HashMap::new(),
            inputs: HashMap::new(),
        };
        for index in 0..module.instructions.len() {
            module.learn(module.instructions[index], index < module.function)?;
        }
        Ok(module)
    }

    /// Notes what an instruction declares.
    fn learn(&mut self, instruction: Instruction, is_global: bool) -> Result<()> {
        /// The decoration of a variable that the graphics card fills.
        const BUILT_IN: u32 = 11;
        let Instruction {
            code,
            of,
            result,
            operands,
            ..
        } = instruction;
        self.types_of.insert(result, of);
        if !is_global {
            return Ok(());
        }
        let known = match code {
            code::DECORATE if operands[1] == BUILT_IN => {
                self.inputs.insert(operands[0], operands[2]);
                return Ok(());
            }
            0 | 2..=17 | 39 | code::VARIABLE | 71..=76 | 317 | 332 => return Ok(()),
            code::TYPE_BOOL => Type::Bool,
            code::TYPE_INT | 22 => Type::Number(operands[0]),
            23 | 24 => Type::Many(operands[0], operands[1]),
            28 => {
                let length = self.constants.get(&operands[1]).copied().flatten();
                Type::Many(operands[0], length.unwrap_or(1) as u32)
            }
            30 => Type::Struct(operands.to_vec()),
            code::TYPE_POINTER => Type::Pointer {
                class: operands[0],
                to: operands[1],
            },
            19 | 25..=27 | 29 | 33 => Type::Other,
            1 | 41..=52 => {
                let number = (code == code::CONSTANT).then(|| {
                    let high = operands.get(1).copied().unwrap_or(0);
                    u64::from(operands[0]) | u64::from(high) << 32
                });
                self.constants.insert(result, number);
                return Ok(());
            }
            _ => return Err(format!("Declarations with the code {code} are not known yet").into()),
        };
        self.types.insert(result, known);
        Ok(())
    }

    pub fn type_of(&self, value: u32) -> u32 {
        self.types_of.get(&value).copied().unwrap_or(0)
    }
    pub fn describe(&self, of: u32) -> &Type {
        self.types.get(&of).unwrap_or(&Type::Other)
    }
    /// Where a pointer leads to, and to what.
    pub fn pointer(&self, value: u32) -> Result<(u32, u32)> {
        match self.describe(self.type_of(value)) {
            Type::Pointer { class, to } => Ok((*class, *to)),
            _ => Err(format!("%{value} is no pointer").into()),
        }
    }
    pub fn is_constant(&self, value: u32) -> bool {
        self.constants.contains_key(&value)
    }
    pub fn number(&self, value: u32) -> Option<u64> {
        self.constants.get(&value).copied().flatten()
    }

    /// Numbers of 32 bits or less in a value of a type, and two for each of 64 bits. O(parts).
    pub fn size(&self, of: u32) -> u32 {
        match self.describe(of) {
            Type::Bool => 1,
            Type::Number(bits) => bits.div_ceil(32),
            Type::Many(of, count) => count * self.size(*of),
            Type::Struct(parts) => parts.iter().map(|part| self.size(*part)).sum(),
            Type::Pointer { .. } => 2,
            Type::Other => 0,
        }
    }
    /// Bytes of a value of a type in a buffer. O(parts).
    pub fn bytes(&self, of: u32) -> u32 {
        match self.describe(of) {
            Type::Number(bits) => bits / 8,
            Type::Many(of, count) => count * self.bytes(*of),
            Type::Struct(parts) => parts.iter().map(|part| self.bytes(*part)).sum(),
            _ => 4 * self.size(of),
        }
    }
    pub fn is_bool(&self, of: u32) -> bool {
        match self.describe(of) {
            Type::Bool => true,
            Type::Many(of, _) => self.is_bool(*of),
            _ => false,
        }
    }
}

/// The blocks of the function that begins at an instruction. O(instructions).
fn blocks(instructions: &[Instruction], function: usize) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut numbers = HashMap::new();
    let mut start = 0;
    for (index, instruction) in instructions.iter().enumerate().skip(function) {
        if instruction.code == code::LABEL {
            numbers.insert(instruction.result, blocks.len());
            start = index;
        } else if instruction.ends_block() {
            blocks.push(Block {
                instructions: start..index + 1,
                successors: Vec::new(),
                after_loop: None,
            });
        }
    }
    for block in &mut blocks {
        let end = block.instructions.end;
        let last = instructions[end - 1];
        let labels: Vec<u32> = match last.code {
            code::BRANCH => vec![last.operands[0]],
            code::BRANCH_CONDITIONAL => last.operands[1..3].to_vec(),
            // The one for all other values, and then pairs of a value and a label.
            code::SWITCH => (last.operands[1..].iter().step_by(2).copied()).collect(),
            _ => Vec::new(),
        };
        block.successors = labels.iter().map(|label| numbers[label]).collect();
        let merge = instructions[end - 2];
        if merge.code == code::LOOP_MERGE {
            block.after_loop = Some(numbers[&merge.operands[0]]);
        }
    }
    blocks
}

//! What each instruction of a shader costs.
//!
//! The numbers are those of AMD's RDNA cards: an operation of one lane counts as one, and one that the
//! hardware does at a quarter of the speed, or in several steps, as that many.

use crate::count::{
    spirv::{Instruction, Module, class, code},
    varying::Varying,
};
use jord::gpu::Result;

/// The kinds of work, in the order of [`Work`].
#[derive(Clone, Copy)]
pub enum Kind {
    /// Arithmetic of one lane.
    Lane,
    /// Work that a card does once for a whole group of lanes: what has the same result for all of
    /// them, masks of lanes, branches, and barriers.
    Group,
    /// Filtered reads of images.
    Sample,
    /// Reads and writes of single texels.
    Texel,
    /// Accesses to the memory that a workgroup shares, and all atomics.
    Shared,
    /// Bytes read from buffers.
    Read,
    /// Bytes written to buffers.
    Written,
}
pub const KINDS: usize = 7;

/// How much there is of each [`Kind`].
pub type Work = [u32; KINDS];

fn some(kind: Kind, amount: u32) -> Work {
    let mut work = Work::default();
    work[kind as usize] = amount;
    work
}

/// Operations of one lane for a division of whole numbers, which the hardware cannot do, and for
/// one by a constant.
const DIVISION: u32 = 20;
const CONSTANT_DIVISION: u32 = 6;
/// For one at a quarter of the speed: products of whole numbers, reciprocals, roots, and powers.
const SLOW: u32 = 4;

/// What an instruction does each time that one invocation comes to it. Fails for one that it does not
/// know. O(parts of its types).
pub fn work(
    module: &Module,
    varying: &Varying,
    instruction: &Instruction,
    block: usize,
) -> Result<Work> {
    let Instruction { of, operands, .. } = *instruction;
    let size = module.size(of);
    // What a variable of its own holds can differ, even if its place does not.
    let is_varied = varying.is_varied(instruction, block)
        || instruction.code == code::LOAD && varying.makes_varied(instruction);
    let is_power = |value: u32| module.number(value).is_some_and(u64::is_power_of_two);
    let lane = |amount| {
        Ok(some(
            if is_varied { Kind::Lane } else { Kind::Group },
            amount,
        ))
    };
    let group = |amount| Ok(some(Kind::Group, amount));
    // Where only some lanes go, the others are turned off before and on again after it.
    let branch = if is_varied { 3 } else { 1 };
    // Those of one operand.
    let size_of = |index: usize| module.size(module.type_of(operands[index]));
    let free = Ok(Work::default());
    // Each line names its instructions as the specification of SPIR-V does.
    match instruction.code {
        // Nop, Undef, Line, FunctionEnd, NoLine.
        0 | 1 | 8 | 56 | 317 | code::FUNCTION | code::VARIABLE => free,
        // ImageTexelPointer, VectorShuffle, CompositeConstruct, -Extract, -Insert, CopyObject,
        // Transpose, SampledImage, Image, ConvertPtrToU, ConvertUToPtr, Bitcast, CopyLogical: names for
        // what is there already.
        60 | 79..=84 | 86 | 100 | 117 | 120 | 124 | 400 => free,
        // Kill, Return, ReturnValue, Unreachable, TerminateInvocation.
        code::PHI..=code::BRANCH | 252..=255 | 4416 => free,
        // FNegate: part of the next operation.
        127 => free,
        code::EXT_INST => lane(extended(module, operands, size)?),
        code::LOAD | code::STORE => access(module, varying, instruction, is_varied),
        code::ACCESS_CHAIN..=code::PTR_ACCESS_CHAIN => {
            let (class, _) = module.pointer(instruction.result)?;
            let looked_up = (operands[1..].iter()).filter(|&&index| !module.is_constant(index));
            // A product and a sum for each index into a buffer.
            let each = match class {
                class::PHYSICAL_STORAGE_BUFFER | class::STORAGE_BUFFER | class::UNIFORM => 2,
                _ => 1,
            };
            lane(each * looked_up.count() as u32)
        }
        // VectorExtractDynamic, VectorInsertDynamic: comparing with each place, and choosing.
        77 => lane(2 * (size_of(0) - 1)),
        78 => lane(2 * size),
        // ImageSampleImplicitLod, ImageSampleExplicitLod, ImageGather.
        87 | 88 | 96 => Ok(some(Kind::Sample, 1)),
        // ImageFetch, ImageRead, ImageWrite.
        95 | 98 | 99 => Ok(some(Kind::Texel, 1)),
        // ImageQuery...: parts of the description of the image.
        103..=107 => group(2),
        // Convert..., UConvert, SConvert, FConvert.
        109..=115 => lane(size.min(size_of(0))),
        // SNegate, FAdd, ISub, FSub, FMul, VectorTimesScalar, MatrixTimesScalar, Shift..., Bitwise...,
        // Not, BitField...Extract, BitReverse, BitCount.
        code::I_ADD | 126 | 129..=131 | 133 | 142 | 143 | 194..=200 | 202..=205 => lane(size),
        // BitFieldInsert.
        201 => lane(2 * size),
        // IMul.
        132 if operands.iter().any(|&factor| is_power(factor)) => lane(size),
        132 => lane(SLOW * size),
        // UDiv, SDiv, UMod, SRem, SMod.
        134 | 137 | 139 if is_power(operands[1]) => lane(size),
        134 | 135 | 137..=139 if module.is_constant(operands[1]) => lane(CONSTANT_DIVISION * size),
        134 | 135 | 137..=139 => lane(DIVISION * size),
        // FDiv: a product with the reciprocal.
        136 if module.is_constant(operands[1]) => lane(size),
        136 => lane((SLOW + 1) * size),
        // FRem, FMod.
        140 | 141 if module.is_constant(operands[1]) => lane(3 * size),
        140 | 141 => lane((SLOW + 3) * size),
        // VectorTimesMatrix, MatrixTimesVector: a product with a sum for each number of the matrix.
        144 | 145 => lane(size_of(0).max(size_of(1))),
        // Dot.
        148 => lane(size_of(0)),
        // IAddCarry, ISubBorrow, UMulExtended, SMulExtended.
        149 | 150 => lane(2 * size),
        151 | 152 => lane(SLOW * size),
        // Any, All, Logical...: what only is true or false is a mask of lanes.
        154 | 155 => group(size_of(0) - 1),
        164..=168 => group(size),
        code::SELECT if module.is_bool(of) => group(2 * size),
        code::SELECT => lane(size),
        // IsNan, IsInf, and all comparisons.
        156 | 157 | 170..=191 => lane(size_of(0)),
        // ControlBarrier, MemoryBarrier.
        224 | 225 => group(1),
        // Atomic..., also those of floating-point numbers.
        227..=242 | 5614 | 5615 | 6035 => Ok(some(Kind::Shared, 1)),
        code::BRANCH_CONDITIONAL => group(branch),
        code::SWITCH if module.is_constant(operands[0]) => free,
        code::SWITCH => {
            // The value, the block for all others, and pairs of a number and a block.
            let cases = (operands.len() as u32 - 2) / 2;
            let mut work = lane(cases)?;
            work[Kind::Group as usize] += cases * branch;
            Ok(work)
        }
        // GroupNonUniformElect, -All, -Any, -Ballot, -InverseBallot, -BallotBitExtract, -BallotFind...
        333..=335 | 339..=341 | 343 | 344 => group(1),
        // GroupNonUniformBallotBitCount.
        342 => group(2),
        // GroupNonUniformAllEqual, -Broadcast, -BroadcastFirst.
        336..=338 => Ok(some(Kind::Lane, size)),
        // GroupNonUniformShuffle..., -Quad...
        345..=348 | 365 | 366 => Ok(some(Kind::Lane, 4 * size)),
        // Sums, products, and so on of the group: in steps that reach twice as far each time.
        349..=364 => Ok(some(Kind::Lane, 8 * size)),
        unknown => Err(format!("Nobody has said yet what the instruction {unknown} costs").into()),
    }
}

/// A load or a store.
fn access(
    module: &Module,
    varying: &Varying,
    instruction: &Instruction,
    is_varied: bool,
) -> Result<Work> {
    let pointer = instruction.operands[0];
    let (class, to) = module.pointer(pointer)?;
    let is_load = instruction.code == code::LOAD;
    let work = match class {
        // Registers that are there when the shader starts.
        class::INPUT | class::PUSH_CONSTANT => Work::default(),
        // The description of an image.
        class::UNIFORM_CONSTANT => some(Kind::Group, 1),
        class::FUNCTION | class::PRIVATE => {
            // Only a place that is looked up has to be moved.
            let is_whole = varying.root(pointer) == pointer;
            let kind = if is_varied { Kind::Lane } else { Kind::Group };
            some(kind, if is_whole { 0 } else { module.size(to) })
        }
        class::WORKGROUP => some(Kind::Shared, module.size(to).div_ceil(4)),
        class::PHYSICAL_STORAGE_BUFFER | class::STORAGE_BUFFER | class::UNIFORM => {
            match (is_load, is_varied) {
                (true, true) => some(Kind::Read, module.bytes(to)),
                // Up to 64 bytes at once.
                (true, false) => some(Kind::Group, module.bytes(to).div_ceil(64)),
                (false, _) => some(Kind::Written, module.bytes(to)),
            }
        }
        _ => return Err(format!("Memory of the class {class} is not known yet").into()),
    };
    Ok(work)
}

/// Operations of one lane for an instruction of the set `GLSL.std.450`, with a result of so many numbers.
fn extended(module: &Module, operands: &[u32], size: u32) -> Result<u32> {
    let of = module.size(module.type_of(operands[2]));
    let each = match operands[1] {
        // FAbs: part of the next operation.
        4 => 0,
        // Round, RoundEven, Trunc, SAbs, Floor, Ceil, Fract, all of ...Min, ...Max, and ...Clamp, Step,
        // Fma, Ldexp, FindILsb.
        1..=3 | 5 | 8..=10 | 37..=45 | 48 | 50 | 53 | 73 | 79..=81 => 1,
        // FSign, SSign, FMix, FindSMsb, FindUMsb.
        6 | 7 | 46 | 74 | 75 => 2,
        // Sin, Cos: of a share of a turn. Tan.
        13 | 14 => SLOW + 1,
        15 => 2 * SLOW + 3,
        // Asin, Acos, Atan, Atan2.
        16..=18 => 14,
        25 => 22,
        // Exp2, Log2, Sqrt, InverseSqrt.
        29..=32 => SLOW,
        // Exp, Log, Pow: from those with the base 2.
        27 | 28 => SLOW + 1,
        26 => 2 * SLOW + 1,
        // SmoothStep.
        49 => 6,
        // Pack..., Unpack...
        54..=58 | 60..=64 => return Ok(2),
        // Length, Distance, Cross, Normalize, Reflect.
        66 => return Ok(of + SLOW),
        67 => return Ok(2 * of + SLOW),
        68 => return Ok(6),
        69 => return Ok(2 * of + SLOW),
        71 => return Ok(2 * of + 1),
        unknown => {
            return Err(format!("Nobody has said yet what the function {unknown} costs").into());
        }
    };
    Ok(each * size)
}

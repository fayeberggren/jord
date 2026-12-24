//! Adds counters to a compiled shader.

use crate::count::{
    spirv::{Instruction, Module, class, code},
    varying::Varying,
    work::{KINDS, Work, work},
};
use jord::gpu::Result;

/// What a shader has done: how much of each [`crate::count::work::Kind`], and then how many
/// invocations it had. The graphics card adds to them in halves, the lower one first.
pub type Counters = [u64; KINDS + 1];

/// The words of a shader that does the same, and also adds its work to the [`Counters`] at an address.
///
/// Each block adds what it does to numbers of the invocation, which it adds to the counters when it
/// ends. Nothing that the shader itself uses changes. O(what [`Varying::new`] takes).
pub fn counted(words: &[u32], counters: u64) -> Result<Vec<u32>> {
    let module = Module::new(words)?;
    let varying = Varying::new(&module)?;
    let mut writer = Writer::new(&module, words, counters);
    writer.declare();
    writer.copy(module.function..module.blocks[0].instructions.start);
    for (index, block) in module.blocks.iter().enumerate() {
        let instructions = block.instructions.clone();
        let mut total = Work::default();
        for instruction in &module.instructions[instructions.clone()] {
            let work = work(&module, &varying, instruction, index)?;
            for (total, more) in total.iter_mut().zip(work) {
                *total += more;
            }
        }
        // How a loop or a choice ends is said right before the last instruction.
        let is_merge = |instruction: &Instruction| {
            matches!(instruction.code, code::LOOP_MERGE | code::SELECTION_MERGE)
        };
        let last = instructions.end - 1;
        let end = last - usize::from(is_merge(&module.instructions[last - 1]));
        writer.copy(instructions.start..end);
        writer.add(total);
        if matches!(module.instructions[last].code, 252 | code::RETURN | 4416) {
            writer.finish();
        }
        writer.copy(end..instructions.end);
    }
    writer.copy(module.instructions.len() - 1..module.instructions.len());
    Ok(writer.done())
}

/// The new shader, with the names of what the counters need in it.
struct Writer<'a> {
    module: &'a Module<'a>,
    words: Vec<u32>,
    /// The next name that is free.
    next: u32,
    address: u64,
    number: u32,
    long: u32,
    truth: u32,
    to_counter: u32,
    zero: u32,
    one: u32,
    /// The numbers of the invocation.
    own: [u32; KINDS],
    /// The addresses of the halves of each counter.
    places: [[u32; 2]; KINDS + 1],
    /// Constants for each amount that was added so far.
    amounts: Vec<(u32, u32)>,
    /// Where the constants go, once all are known.
    constants_at: usize,
}
impl<'a> Writer<'a> {
    fn new(module: &'a Module<'a>, words: &[u32], address: u64) -> Self {
        Self {
            module,
            words: words[..5].to_vec(),
            next: words[3],
            address,
            number: 0,
            long: 0,
            truth: 0,
            to_counter: 0,
            zero: 0,
            one: 0,
            own: [0; KINDS],
            places: Default::default(),
            amounts: Vec::new(),
            constants_at: 0,
        }
    }
    fn name(&mut self) -> u32 {
        self.next += 1;
        self.next - 1
    }
    fn write(&mut self, code: u16, operands: &[u32]) {
        (self.words).push((operands.len() as u32 + 1) << 16 | u32::from(code));
        self.words.extend_from_slice(operands);
    }
    /// Writes an instruction with a result of a type, and gives the name of the result.
    fn make(&mut self, code: u16, of: u32, operands: &[u32]) -> u32 {
        let name = self.name();
        self.write(code, &[&[of, name], operands].concat());
        name
    }
    /// O(words).
    fn copy(&mut self, range: std::ops::Range<usize>) {
        for instruction in &self.module.instructions[range] {
            self.words.extend_from_slice(instruction.words);
        }
    }

    /// Copies all that is declared before the function, and adds what the counters need. O(words).
    fn declare(&mut self) {
        let own = std::array::from_fn(|_| self.name());
        self.own = own;
        for instruction in &self.module.instructions[..self.module.function] {
            let start = self.words.len();
            self.words.extend_from_slice(instruction.words);
            // It has to list all variables that it uses.
            if instruction.code == code::ENTRY_POINT {
                self.words.extend(own);
                self.words[start] += (KINDS as u32) << 16;
            }
        }
        // Numbers may have only one type of each form.
        self.number = self.type_of(code::TYPE_INT, &[32, 0]);
        self.long = self.type_of(code::TYPE_INT, &[64, 0]);
        self.truth = self.type_of(code::TYPE_BOOL, &[]);
        self.to_counter = self.name();
        let (to_counter, to_own) = (self.to_counter, self.name());
        let number = self.number;
        self.write(
            code::TYPE_POINTER,
            &[to_counter, class::PHYSICAL_STORAGE_BUFFER, number],
        );
        self.write(code::TYPE_POINTER, &[to_own, class::PRIVATE, number]);
        self.zero = self.make(code::CONSTANT, number, &[0]);
        self.one = self.make(code::CONSTANT, number, &[1]);
        for name in own {
            let words = [to_own, name, class::PRIVATE, self.zero];
            self.write(code::VARIABLE, &words);
        }
        for index in 0..=KINDS {
            self.places[index] = [0, 4].map(|half| {
                let place = self.address + 8 * index as u64 + half;
                self.make(
                    code::CONSTANT,
                    self.long,
                    &[place as u32, (place >> 32) as u32],
                )
            });
        }
        self.constants_at = self.words.len();
    }
    /// The type with these operands, which is there already or new. O(instructions).
    fn type_of(&mut self, code: u16, operands: &[u32]) -> u32 {
        let declared = &self.module.instructions[..self.module.function];
        let same = |other: &&Instruction| other.code == code && other.operands == operands;
        if let Some(found) = declared.iter().find(same) {
            return found.result;
        }
        let name = self.name();
        self.write(code, &[&[name], operands].concat());
        name
    }

    /// Adds to the numbers of the invocation. O(amounts so far).
    fn add(&mut self, work: Work) {
        for (own, amount) in self.own.into_iter().zip(work) {
            if amount == 0 {
                continue;
            }
            let known = self.amounts.iter().find(|(other, _)| *other == amount);
            let amount = match known {
                Some((_, name)) => *name,
                None => {
                    let name = self.name();
                    self.amounts.push((amount, name));
                    name
                }
            };
            let before = self.make(code::LOAD, self.number, &[own]);
            let after = self.make(code::I_ADD, self.number, &[before, amount]);
            self.write(code::STORE, &[own, after]);
        }
    }
    /// Adds the numbers of the invocation to the counters, and one for itself.
    fn finish(&mut self) {
        for index in 0..=KINDS {
            let amount = match self.own.get(index) {
                Some(own) => self.make(code::LOAD, self.number, &[*own]),
                None => self.one,
            };
            let [low, high] = self.places[index];
            let before = self.add_to(low, amount);
            let after = self.make(code::I_ADD, self.number, &[before, amount]);
            // What does not fit into the lower half goes on to the upper one.
            let is_over = self.make(code::U_LESS_THAN, self.truth, &[after, before]);
            let carry = self.make(code::SELECT, self.number, &[is_over, self.one, self.zero]);
            self.add_to(high, carry);
        }
    }
    /// Adds to a half of a counter, and gives what it was before.
    fn add_to(&mut self, place: u32, amount: u32) -> u32 {
        let pointer = self.make(code::CONVERT_U_TO_PTR, self.to_counter, &[place]);
        // Among all of the device, and in no order with anything else.
        let (scope, order) = (self.one, self.zero);
        self.make(
            code::ATOMIC_I_ADD,
            self.number,
            &[pointer, scope, order, amount],
        )
    }

    /// The finished shader. O(words).
    fn done(mut self) -> Vec<u32> {
        let mut constants = Vec::new();
        for (amount, name) in &self.amounts {
            constants.extend([
                4 << 16 | u32::from(code::CONSTANT),
                self.number,
                *name,
                *amount,
            ]);
        }
        let at = self.constants_at;
        self.words.splice(at..at, constants);
        self.words[3] = self.next;
        self.words
    }
}

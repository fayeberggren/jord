//! The compiled shaders in few bytes. `build.rs` packs them, and the game unpacks them when it
//! starts. Both compile this file.
//!
//! A shader is a list of instructions, each of a few words of 32 bits. The same code is in many
//! shaders, and in many places of one, so that most words can be guessed from those before them.
//! Both sides make the same guesses. What is stored is whether they are right, and the word where
//! none is. Arithmetic coding does that in much less than a bit for what is likely.

/// Those of the game, in the order in which they are packed.
pub const SHADERS: [&str; 16] = [
    "openness.comp",
    "place_gas.comp",
    "link_gas.comp",
    "trace_beams.comp",
    "trace.comp",
    "list_gas.comp",
    "gather_gas.comp",
    "draw_gas.comp",
    "draw_dots.comp",
    "update_gas.comp",
    "plan_gas.comp",
    "make_gas.comp",
    "shade.comp",
    "find_edges.comp",
    "smooth_edges.comp",
    "trace_edges.comp",
];

/// Unpacks shaders as far as they are asked for.
pub struct Shaders<'a> {
    model: Model<Unpacker<'a>>,
    unpacked: Vec<Vec<u32>>,
}
impl<'a> Shaders<'a> {
    pub fn new(packed: &'a [u8]) -> Self {
        Self {
            model: Model::new(Unpacker::new(packed), 0),
            unpacked: Vec::new(),
        }
    }
    /// The words of a shader. O(words up to there that are not unpacked yet).
    pub fn words(&mut self, name: &str) -> &[u32] {
        let index = SHADERS.iter().position(|shader| *shader == name);
        let index = index.expect("a shader of that name");
        while self.unpacked.len() <= index {
            self.unpacked.push(self.model.shader(&[]));
        }
        &self.unpacked[index]
    }
    /// The words of one that is packed separately, but with everything that is known from
    /// [`SHADERS`]. O(its words + those that are not unpacked yet).
    pub fn another(&mut self, packed: &'a [u8]) -> Vec<u32> {
        self.words(SHADERS[SHADERS.len() - 1]);
        self.model.coder = Unpacker::new(packed);
        self.model.shader(&[])
    }
}

/// One end of the stream of bits.
pub trait Coder {
    /// Passes on a bit that is set with a chance of so many in 2^16. Whoever unpacks gives any bit
    /// and gets the right one.
    fn pass(&mut self, chance: u32, bit: bool) -> bool;
}
/// The end where bits come out. All that has come so far has narrowed down where in the first range
/// a number lies, of which `packed` holds the digits.
struct Unpacker<'a> {
    packed: std::slice::Iter<'a, u8>,
    /// How long the part is that is left.
    range: u32,
    /// How far the number is from its beginning.
    place: u32,
}
impl<'a> Unpacker<'a> {
    fn new(packed: &'a [u8]) -> Self {
        let mut unpacker = Self {
            packed: packed.iter(),
            range: u32::MAX,
            place: 0,
        };
        for _ in 0..4 {
            unpacker.read();
        }
        unpacker
    }
    fn read(&mut self) {
        self.place = self.place << 8 | u32::from(*self.packed.next().unwrap_or(&0));
    }
}
impl Coder for Unpacker<'_> {
    fn pass(&mut self, chance: u32, _: bool) -> bool {
        let part = (self.range >> 16) * chance;
        let bit = self.place < part;
        if bit {
            self.range = part;
        } else {
            self.place -= part;
            self.range -= part;
        }
        while self.range < 1 << 24 {
            self.range <<= 8;
            self.read();
        }
        bit
    }
}

/// How often a bit has been set.
#[derive(Clone, Copy)]
struct Chance {
    /// In 2^16.
    share: u16,
    /// Bits seen, up to [`Self::MEMORY`].
    count: u16,
}
impl Chance {
    const UNKNOWN: Self = Self {
        share: 1 << 15,
        count: 0,
    };
    /// Of about so many bits, the later ones count more than those before.
    const MEMORY: u16 = 20;
    /// How much of the way to the bit just seen the chance goes, in 2^14, by the bits seen before.
    const STEPS: [i32; Self::MEMORY as usize + 1] = {
        let mut steps = [0; _];
        let mut count = 0;
        while count < steps.len() {
            steps[count] = (1 << 15) / (2 * count as i32 + 3);
            count += 1;
        }
        steps
    };

    fn pass(&mut self, coder: &mut impl Coder, bit: bool) -> bool {
        // Nothing is ever certain.
        let bit = coder.pass(
            u32::from(self.share).clamp(1 << 5, (1 << 16) - (1 << 5)),
            bit,
        );
        let way = if bit { 0xffff } else { 0 } - i32::from(self.share);
        self.share =
            (i32::from(self.share) + ((way * Self::STEPS[usize::from(self.count)]) >> 14)) as u16;
        self.count = (self.count + 1).min(Self::MEMORY);
        bit
    }
}

/// What came last after some symbols.
#[derive(Clone, Copy, Default)]
struct Guess {
    symbol: u64,
    /// How often in a row, or none if nothing did yet.
    count: usize,
}
impl Guess {
    const MOST: usize = 15;
    /// From so many on, one symbol that is different does not replace it.
    const FIRM: usize = 8;

    fn learn(&mut self, symbol: u64) {
        if self.count > 0 && self.symbol == symbol {
            self.count = (self.count + 1).min(Self::MOST);
        } else if self.count >= Self::FIRM {
            self.count /= 2;
        } else {
            *self = Self { symbol, count: 1 };
        }
    }
}

/// Makes a number of some others that seems random.
fn mixed(a: u32, b: u32) -> u32 {
    ((a.wrapping_mul(0x9e37_79b1) ^ b).wrapping_mul(0x85eb_ca6b)).rotate_left(13)
}
/// A place in a table of 2^`shift` entries.
fn place(number: u32, shift: u32) -> usize {
    (number.wrapping_mul(0x9e37_79b1) >> (32 - shift)) as usize
}

/// What both ends know about shaders. It passes on symbols, which stand for words.
pub struct Model<C> {
    pub coder: C,
    /// Of the bits of numbers, by what the number is for and the bits before.
    bits: Vec<Chance>,
    /// By what the symbol is for, and as many symbols before it as [`Self::REACH`] says.
    guesses: [Vec<Guess>; 2],
    /// That a guess is right, by how good the ones before were.
    trust: Vec<Chance>,
    /// Whether the last ones were right, a bit for each.
    record: usize,
    /// The last symbols, the latest first.
    symbols: [u64; 6],
    /// Ids below this one mean the same in all shaders. The others count the results of one.
    first_own: u32,
}
impl<C: Coder> Model<C> {
    const BITS_SHIFT: u32 = 19;
    /// Bits of a number that are passed on together.
    const DIGIT: u32 = 4;
    const GUESSES_SHIFT: u32 = 16;
    const REACH: [usize; 2] = [6, 2];
    /// How many of the last guesses count.
    const RECORD: usize = 1 << 4;

    /// Whoever unpacks gives any number of shared ids.
    pub fn new(coder: C, first_own: u32) -> Self {
        let mut model = Self {
            coder,
            bits: vec![Chance::UNKNOWN; 1 << Self::BITS_SHIFT],
            guesses: [(); 2].map(|()| vec![Guess::default(); 1 << Self::GUESSES_SHIFT]),
            trust: vec![Chance::UNKNOWN; 2 * (Guess::MOST + 1) * Self::RECORD],
            record: 0,
            symbols: [0; 6],
            first_own: 0,
        };
        model.first_own = model.symbol(0, first_own.into()) as u32;
        model
    }

    /// Passes on a shader and returns it. Whoever unpacks gives none. O(words).
    pub fn shader(&mut self, given: &[u32]) -> Vec<u32> {
        const HEADER: u32 = 5;
        let word_at = |index: usize| given.get(index).copied().unwrap_or(0);
        let length = self.symbol(0, given.len() as u64) as usize;
        let mut words = Vec::with_capacity(length);
        for index in 0..HEADER {
            words.push(self.symbol(index + 1, word_at(index as usize).into()) as u32);
        }
        // The id of the next result.
        let mut next = self.first_own;
        let mut opcode = 0;
        while words.len() < length {
            // Its length is in the upper half.
            let start = self.symbol(opcode << 4, word_at(words.len()).into()) as u32;
            words.push(start);
            opcode = start & 0xffff;
            for index in 1..start >> 16 {
                // 0 for a new result, odd for how long ago a result was made, and otherwise the word.
                let word = word_at(words.len());
                let symbol = match word {
                    _ if word == next => 0,
                    _ if (self.first_own..next).contains(&word) => u64::from(next - word) * 2 - 1,
                    _ => u64::from(word) * 2 + 2,
                };
                let symbol = self.symbol(opcode << 4 | index.min(15), symbol);
                words.push(match symbol {
                    0 => next,
                    _ if symbol % 2 == 1 => next.wrapping_sub(symbol.div_ceil(2) as u32),
                    _ => (symbol / 2 - 1) as u32,
                });
                next += u32::from(symbol == 0);
            }
        }
        words
    }
    /// Passes on a symbol for some purpose. O(1).
    fn symbol(&mut self, purpose: u32, given: u64) -> u64 {
        let slots = Self::REACH.map(|reach| {
            let before = self.symbols[..reach].iter();
            place(
                before.fold(purpose, |all, symbol| mixed(all, *symbol as u32)),
                Self::GUESSES_SHIFT,
            )
        });
        let mut found = None;
        let mut wrong = None;
        for (index, slot) in slots.into_iter().enumerate() {
            let Guess { symbol, count } = self.guesses[index][slot];
            if found.is_some() || count == 0 || wrong == Some(symbol) {
                continue;
            }
            let trust = (index * (Guess::MOST + 1) + count) * Self::RECORD + self.record;
            let is_right = self.trust[trust].pass(&mut self.coder, symbol == given);
            self.record = (self.record << 1 | usize::from(is_right)) % Self::RECORD;
            if is_right {
                found = Some(symbol);
            } else {
                wrong = Some(symbol);
            }
        }
        let symbol = found.unwrap_or_else(|| self.number(purpose, given));
        for (guesses, slot) in self.guesses.iter_mut().zip(slots) {
            guesses[slot].learn(symbol);
        }
        self.symbols.rotate_right(1);
        self.symbols[0] = symbol;
        symbol
    }
    /// Passes on a number for some purpose: how many bits it has, and then these from the highest
    /// on. O(1).
    fn number(&mut self, purpose: u32, given: u64) -> u64 {
        // Its highest bit is always set.
        let given = given + 1;
        let quarter = self.digit(purpose, Self::DIGIT, given.ilog2() / 4);
        let purpose = mixed(purpose, quarter + 1);
        let rest = self.digit(purpose, 2, given.ilog2() % 4);
        let purpose = mixed(purpose, rest + 1);
        let mut left = 4 * quarter + rest;
        let mut number = 1;
        while left > 0 {
            let width = left.min(Self::DIGIT);
            left -= width;
            let digit = self.digit(
                mixed(purpose, number as u32),
                width,
                (given >> left) as u32 % (1 << width),
            );
            number = number << width | u64::from(digit);
        }
        number - 1
    }
    /// Passes on a number of up to [`Self::DIGIT`] bits. O(1).
    fn digit(&mut self, purpose: u32, width: u32, given: u32) -> u32 {
        // The chances of all its bits lie together, as memory is slow.
        let slot = place(purpose, Self::BITS_SHIFT - Self::DIGIT) << Self::DIGIT;
        let chances = &mut self.bits[slot..][..1 << Self::DIGIT];
        let mut digit = 1;
        for shift in (0..width).rev() {
            let bit = chances[digit].pass(&mut self.coder, given >> shift & 1 == 1);
            digit = digit << 1 | usize::from(bit);
        }
        digit as u32 - (1 << width)
    }
}

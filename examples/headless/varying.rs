//! Finds out which values can differ between the invocations that a graphics card runs in step. It
//! works out all others once for the whole group.

use crate::count::spirv::{Block, Instruction, Module, class, code};
use jord::gpu::Result;
use std::collections::{BTreeSet, HashMap, HashSet};

/// The values, pointers, and variables of a shader that can differ within a group.
///
/// Where invocations go different ways, this follows the ways until they meet: from then on, a value
/// that depends on the way differs, and so does one that a loop leaves, if they leave it at different
/// times.
pub struct Varying<'a> {
    module: &'a Module<'a>,
    values: HashSet<u32>,
    /// The variable that each pointer leads into, if it is one of the shader's own.
    roots: HashMap<u32, u32>,
    /// The block that makes each value.
    makers: HashMap<u32, usize>,
    /// Blocks where ways meet that some invocations went, and some not.
    joins: HashSet<usize>,
    /// Blocks that only some of the invocations may be in.
    partial: HashSet<usize>,
    /// The blocks of each loop, by the one that begins it, and of those that invocations leave at
    /// different times.
    loops: Vec<(usize, HashSet<usize>)>,
    uneven: Vec<usize>,
}

/// A way on from a block, with the number that tells it from others.
type Way = (usize, usize);

impl<'a> Varying<'a> {
    /// O(rounds * (instructions + blocks * ways that part)), where a round follows what the last one
    /// has found, until there is nothing new.
    pub fn new(module: &'a Module<'a>) -> Result<Self> {
        let blocks = &module.blocks;
        let mut varying = Self {
            module,
            values: HashSet::new(),
            roots: HashMap::new(),
            makers: HashMap::new(),
            joins: HashSet::new(),
            partial: HashSet::new(),
            loops: (0..blocks.len())
                .filter_map(|start| {
                    Some((start, loop_from(blocks, start, blocks[start].after_loop?)))
                })
                .collect(),
            uneven: Vec::new(),
        };
        for (variable, input) in &module.inputs {
            match input {
                // Numbers of groups, and how many lanes a group has.
                24..=26 | 36 | 38 | 40 => {}
                // Numbers of invocations.
                27..=29 | 41 => {
                    varying.values.insert(*variable);
                }
                _ => return Err(format!("The input {input} is not known yet").into()),
            }
        }
        for (index, block) in blocks.iter().enumerate() {
            for instruction in &module.instructions[block.instructions.clone()] {
                varying.makers.insert(instruction.result, index);
            }
        }
        let (order, ways) = ordered(blocks);
        let mut parted = HashSet::new();
        loop {
            let before = varying.found();
            for index in 0..blocks.len() {
                varying.look_at(index)?;
                let last = module.instructions[blocks[index].instructions.end - 1];
                let parts = matches!(last.code, code::BRANCH_CONDITIONAL | code::SWITCH)
                    && varying.differs(last.operands[0], index);
                if parts && parted.insert(index) {
                    varying.part(index, &order, &ways);
                }
            }
            if varying.found() == before {
                return Ok(varying);
            }
        }
    }
    fn found(&self) -> [usize; 4] {
        [
            self.values.len(),
            self.joins.len(),
            self.partial.len(),
            self.uneven.len(),
        ]
    }

    /// Whether a value that a block uses can differ within a group. O(loops).
    fn differs(&self, value: u32, user: usize) -> bool {
        self.values.contains(&value)
            || (self.makers.get(&value)).is_some_and(|maker| {
                self.uneven.iter().any(|&index| {
                    let blocks = &self.loops[index].1;
                    blocks.contains(maker) && !blocks.contains(&user)
                })
            })
    }
    /// Whether any value that an instruction uses can differ within a group. O(values * loops).
    pub fn is_varied(&self, instruction: &Instruction, block: usize) -> bool {
        let mut values = instruction.values();
        values.any(|value| self.differs(value, block))
    }
    /// Whether what an instruction makes can.
    pub fn makes_varied(&self, instruction: &Instruction) -> bool {
        self.values.contains(&instruction.result)
    }

    /// Notes what the instructions of a block make different. O(instructions).
    fn look_at(&mut self, index: usize) -> Result<()> {
        let module = self.module;
        for instruction in &module.instructions[module.blocks[index].instructions.clone()] {
            let is_varied = self.is_varied(instruction, index);
            let operands = instruction.operands;
            let differs = match instruction.code {
                // Between pairs of a value and the block before.
                code::PHI => {
                    self.joins.contains(&index)
                        || (operands.iter().step_by(2)).any(|&value| self.differs(value, index))
                }
                code::ACCESS_CHAIN..=code::PTR_ACCESS_CHAIN => {
                    let root = self.root(operands[0]);
                    self.roots.insert(instruction.result, root);
                    is_varied
                }
                code::STORE => {
                    let (class, _) = module.pointer(operands[0])?;
                    let is_own = matches!(class, class::FUNCTION | class::PRIVATE);
                    if is_own && (is_varied || self.partial.contains(&index)) {
                        self.values.insert(self.root(operands[0]));
                    }
                    false
                }
                code::LOAD => is_varied || self.values.contains(&self.root(operands[0])),
                // Atomics follow each other, and so each one gets another result.
                227 | 229..=242 | 5614 | 5615 | 6035 => true,
                // One of the group is chosen, bits of a mask, and values of other invocations.
                333 | 340 | 341 | 345..=348 | 365 | 366 => true,
                // The whole group gets the same.
                334..=339 | 343 | 344 => false,
                // Unless each one gets what those before it have.
                342 | 349..=364 => operands[1] != 0,
                _ => is_varied,
            };
            if differs && instruction.result != 0 {
                self.values.insert(instruction.result);
            }
        }
        Ok(())
    }
    /// The variable that a pointer leads into, or the pointer itself. O(1).
    pub fn root(&self, pointer: u32) -> u32 {
        self.roots.get(&pointer).copied().unwrap_or(pointer)
    }

    /// Follows the ways that part after a block until all that go on are at the same one.
    /// O(blocks * log blocks).
    fn part(&mut self, from: usize, order: &[usize], ways: &[Vec<Way>]) {
        // Which of the ways has reached a block, or the block itself where several have.
        let mut names: HashMap<usize, usize> = HashMap::new();
        // Blocks that were reached and not left yet, the first in order first.
        let mut open = BTreeSet::new();
        let mut joins = HashSet::new();
        let mut next = ways[from].clone();
        loop {
            for (target, name) in next {
                if (names.insert(target, name)).is_some_and(|other| other != name) {
                    names.insert(target, target);
                    joins.insert(target);
                }
                open.insert((order[target], target));
            }
            if open.len() < 2 {
                break;
            }
            let (_, block) = open.pop_first().unwrap();
            self.partial.insert(block);
            let name = names[&block];
            next = ways[block]
                .iter()
                .map(|&(target, _)| (target, name))
                .collect();
        }
        for (index, (start, blocks)) in self.loops.iter().enumerate() {
            let after = self.module.blocks[*start].after_loop.unwrap();
            if blocks.contains(&from) && joins.contains(&after) && !self.uneven.contains(&index) {
                self.uneven.push(index);
                self.partial.extend(blocks);
            }
        }
        self.joins.extend(joins);
    }
}

/// The blocks from which a loop goes on, and all others in it. O(blocks).
fn loop_from(blocks: &[Block], start: usize, after: usize) -> HashSet<usize> {
    let mut within = HashSet::from([start]);
    let mut open = vec![start];
    while let Some(block) = open.pop() {
        for &next in &blocks[block].successors {
            if next != after && within.insert(next) {
                open.push(next);
            }
        }
    }
    within
}

/// The ways on from each block, where one back to the start of a loop leads to what comes after the
/// loop instead, and the place of each block in an order in which all ways lead on. O(blocks).
fn ordered(blocks: &[Block]) -> (Vec<usize>, Vec<Vec<Way>>) {
    let forward: Vec<Vec<Way>> = (blocks.iter())
        .map(|block| block.successors.iter().map(|&next| (next, next)).collect())
        .collect();
    let mut ways = forward.clone();
    let mut back = Vec::new();
    follow(&forward, |from, to| back.push((from, to)));
    for (from, start) in back {
        let after = blocks[start].after_loop.expect("only loops lead back");
        for way in &mut ways[from] {
            if way.0 == start {
                *way = (after, start);
            }
        }
    }
    let left = follow(&ways, |_, _| unreachable!("nothing leads back any more"));
    let mut order = vec![usize::MAX; blocks.len()];
    for (place, block) in left.into_iter().rev().enumerate() {
        order[block] = place;
    }
    (order, ways)
}

/// Goes through all blocks along their ways, deep before wide, and gives them in the order in which it
/// is done with them. It tells of each way that leads back to a block that it is not done with. O(ways).
fn follow(ways: &[Vec<Way>], mut leads_back: impl FnMut(usize, usize)) -> Vec<usize> {
    let mut done = Vec::new();
    let (mut seen, mut is_done) = (vec![false; ways.len()], vec![false; ways.len()]);
    let mut open = vec![(0, 0)];
    seen[0] = true;
    while let Some((block, way)) = open.pop() {
        let Some(&(next, _)) = ways[block].get(way) else {
            is_done[block] = true;
            done.push(block);
            continue;
        };
        open.push((block, way + 1));
        if !seen[next] {
            seen[next] = true;
            open.push((next, 0));
        } else if !is_done[next] {
            leads_back(block, next);
        }
    }
    done
}

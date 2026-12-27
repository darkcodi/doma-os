//! What was measured a while ago, for the graphs.

use doma_processes::{Look, shares};
use std::collections::{HashMap, VecDeque};

/// As many as fit into the widest graph of a large window.
const KEPT: usize = 1200;

/// Values from 0 to 1, the newest last.
#[derive(Debug, Clone, Default)]
pub struct Line(VecDeque<f32>);

impl Line {
    fn push(&mut self, value: f32) {
        if self.0.len() == KEPT {
            self.0.pop_front();
        }
        self.0.push_back(value);
    }

    pub fn values(&self) -> Vec<f32> {
        self.0.iter().copied().collect()
    }
}

/// What the graphs show.
#[derive(Debug, Clone, Default)]
pub struct History {
    /// For each processor: how busy it was, and how much of that was the kernel.
    pub cores: Vec<(Line, Line)>,
    pub memory: Line,
    /// Processes whose properties are open: their share of one processor, and of the memory.
    pub processes: HashMap<(i32, u64), (Line, Line)>,
    /// How many values there were in all.
    pub passed: usize,
}

impl History {
    /// Nobody has measured for a while.
    pub fn gap(&mut self) {
        let lines = self
            .cores
            .iter_mut()
            .flat_map(|(busy, kernel)| [busy, kernel]);
        let own = self
            .processes
            .values_mut()
            .flat_map(|(cpu, memory)| [cpu, memory]);
        for line in lines.chain(own).chain([&mut self.memory]) {
            line.push(f32::NAN);
        }
        self.passed += 1;
    }

    pub fn add(&mut self, before: Option<&Look>, now: &Look) {
        let computer = &now.computer;
        self.cores
            .resize_with(computer.cores.len(), Default::default);
        let earlier = before.map(|before| &before.computer.cores);
        for (at, (busy, kernel)) in self.cores.iter_mut().enumerate() {
            let core = earlier.and_then(|cores| Some(computer.cores[at].since(cores.get(at)?)));
            let (now_busy, now_kernel) = core.unwrap_or((f32::NAN, f32::NAN));
            busy.push(now_busy);
            kernel.push(now_kernel);
        }
        self.memory.push(used(now) as f32);
        let shares = before.map(|before| shares(before, now)).unwrap_or_default();
        self.processes
            .retain(|key, _| now.get(key.0).is_some_and(|process| process.start == key.1));
        for ((pid, _), (cpu, memory)) in &mut self.processes {
            let share = shares
                .get(pid)
                .map(|share| share * computer.cores.len() as f64);
            cpu.push(share.map_or(f32::NAN, |share| share.min(1.0) as f32));
            let size = now.get(*pid).map_or(0, |process| process.memory);
            memory.push((size as f64 / computer.memory.max(1) as f64) as f32);
        }
        self.passed += 1;
    }
}

/// How much of the memory is used, from 0 to 1.
pub fn used(look: &Look) -> f64 {
    let computer = &look.computer;
    1.0 - computer.free as f64 / computer.memory.max(1) as f64
}

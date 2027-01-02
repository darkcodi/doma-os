//! Puts a program for the kernel together, instruction by instruction. It has ten registers: 0 is for answers, 1 to 5 are for
//! what a call gets and are lost with it, 6 to 9 stay, and 10 is the end of its small memory of 512 bytes.

use std::collections::HashMap;
use std::io;

use crate::load::Table;

pub type Register = u8;

/// What the kernel does for such programs, by its number.
#[derive(Debug, Clone, Copy)]
pub enum Call {
    LookUp = 1,
    Put = 2,
    Remove = 3,
    ThreadAndProcess = 14,
    #[cfg(feature = "projects")]
    CurrentCgroup = 80,
    ReadMemory = 113,
    TimeSinceStart = 125,
    ReadText = 115,
    Reserve = 131,
    Submit = 132,
    PathOf = 147,
    ThisTask = 158,
    TaskRegisters = 175,
    AsUnixSocket = 178,
}

#[derive(Debug, Clone, Copy)]
pub enum If {
    Equal = 0x10,
    More = 0x20,
    /// Some of these bits are set.
    Has = 0x40,
    Not = 0x50,
    /// Without a sign, like `More`.
    Less = 0xa0,
    NotMore = 0xb0,
}

#[derive(Clone, Copy)]
struct Instruction {
    code: u8,
    to: Register,
    from: Register,
    place: i16,
    number: i32,
}

#[derive(Default)]
pub struct Code {
    all: Vec<Instruction>,
    /// Where one jumps to is only known at the end.
    jumps: Vec<(usize, String)>,
    places: HashMap<String, usize>,
}

impl Code {
    fn add(
        &mut self,
        code: u8,
        to: Register,
        from: Register,
        place: i16,
        number: i32,
    ) -> &mut Code {
        self.all.push(Instruction {
            code,
            to,
            from,
            place,
            number,
        });
        self
    }

    /// Eight bytes from a field of a structure.
    pub fn load(&mut self, to: Register, from: Register, field: i16) -> &mut Code {
        self.add(0x79, to, from, field, 0)
    }

    /// Four bytes.
    pub fn load_half(&mut self, to: Register, from: Register, field: i16) -> &mut Code {
        self.add(0x61, to, from, field, 0)
    }

    /// Two bytes.
    pub fn load_quarter(&mut self, to: Register, from: Register, field: i16) -> &mut Code {
        self.add(0x69, to, from, field, 0)
    }

    pub fn store(&mut self, to: Register, place: i16, from: Register) -> &mut Code {
        self.add(0x7b, to, from, place, 0)
    }

    pub fn store_number(&mut self, to: Register, place: i16, number: i32) -> &mut Code {
        self.add(0x7a, to, 0, place, number)
    }

    pub fn copy(&mut self, to: Register, from: Register) -> &mut Code {
        self.add(0xbf, to, from, 0, 0)
    }

    pub fn set(&mut self, to: Register, number: i32) -> &mut Code {
        self.add(0xb7, to, 0, 0, number)
    }

    pub fn plus(&mut self, to: Register, number: i32) -> &mut Code {
        self.add(0x07, to, 0, 0, number)
    }

    /// The first of two numbers of four bytes in one of eight.
    pub fn only_half(&mut self, to: Register) -> &mut Code {
        self.add(0xbc, to, to, 0, 0)
    }

    pub fn upper_half(&mut self, to: Register) -> &mut Code {
        self.add(0x67, to, 0, 0, 32)
    }

    pub fn or(&mut self, to: Register, other: Register) -> &mut Code {
        self.add(0x4f, to, other, 0, 0)
    }

    /// The kernel makes a number of eight bytes of this one, so its highest bit has to be 0. Before [`Code::upper_half`], that is lost.
    pub fn or_number(&mut self, to: Register, number: i32) -> &mut Code {
        self.add(0x47, to, 0, 0, number)
    }

    pub fn and(&mut self, to: Register, number: i32) -> &mut Code {
        self.add(0x57, to, 0, 0, number)
    }

    pub fn add_register(&mut self, to: Register, other: Register) -> &mut Code {
        self.add(0x0f, to, other, 0, 0)
    }

    /// Add to the eight bytes at this address, even when other processors do so too.
    pub fn add_at(&mut self, address: Register, value: Register) -> &mut Code {
        self.add(0xdb, address, value, 0, 0)
    }

    pub fn divide(&mut self, to: Register, by: i32) -> &mut Code {
        self.add(0x37, to, 0, 0, by)
    }

    /// How many instructions there are so far.
    pub fn length(&self) -> usize {
        self.all.len()
    }

    pub fn table(&mut self, to: Register, table: &Table) -> &mut Code {
        self.add(0x18, to, 1, 0, table.number()).add(0, 0, 0, 0, 0)
    }

    pub fn call(&mut self, what: Call) -> &mut Code {
        self.add(0x85, 0, 0, 0, what as i32)
    }

    /// A function that the kernel has for such programs, by its number among the types.
    pub fn call_function(&mut self, number: u32) -> &mut Code {
        self.add(0x85, 0, 2, 0, number as i32)
    }

    /// Looks for what is at this place of the small memory, and has where it is or nothing in register 0.
    pub fn look_up(&mut self, table: &Table, place: i16) -> &mut Code {
        self.table(1, table)
            .copy(2, 10)
            .plus(2, place.into())
            .call(Call::LookUp)
    }

    pub fn jump(&mut self, to: &str) -> &mut Code {
        self.jumps.push((self.all.len(), to.into()));
        self.add(0x05, 0, 0, 0, 0)
    }

    pub fn jump_if(&mut self, one: Register, is: If, number: i32, to: &str) -> &mut Code {
        self.jumps.push((self.all.len(), to.into()));
        self.add(0x05 | is as u8, one, 0, 0, number)
    }

    pub fn jump_if_both(&mut self, one: Register, is: If, other: Register, to: &str) -> &mut Code {
        self.jumps.push((self.all.len(), to.into()));
        self.add(0x0d | is as u8, one, other, 0, 0)
    }

    pub fn here(&mut self, name: &str) -> &mut Code {
        self.places.insert(name.into(), self.all.len());
        self
    }

    pub fn end(&mut self, answer: i32) -> &mut Code {
        self.set(0, answer).add(0x95, 0, 0, 0, 0)
    }

    pub fn bytes(mut self) -> io::Result<Vec<u8>> {
        for (from, to) in &self.jumps {
            let distance = self.places.get(to).map(|to| *to as i64 - *from as i64 - 1);
            self.all[*from].place = distance
                .and_then(|distance| i16::try_from(distance).ok())
                .ok_or_else(|| io::Error::other(format!("nobody can jump to {to}")))?;
        }
        let bytes = |one: &Instruction| {
            let [a, b] = one.place.to_le_bytes();
            let [c, d, e, f] = one.number.to_le_bytes();
            [one.code, one.from << 4 | one.to, a, b, c, d, e, f]
        };
        Ok(self.all.iter().flat_map(bytes).collect())
    }
}

#[test]
fn jumps_find_their_places() {
    let mut code = Code::default();
    code.jump_if(1, If::Equal, 7, "end")
        .copy(2, 10)
        .here("end")
        .end(-1);
    let bytes = code.bytes().unwrap();
    assert_eq!(bytes[..8], [0x15, 0x01, 1, 0, 7, 0, 0, 0]);
    assert_eq!(bytes[8..16], [0xbf, 0xa2, 0, 0, 0, 0, 0, 0]);
    assert_eq!(bytes[16..24], [0xb7, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
    let mut code = Code::default();
    code.jump("nowhere");
    assert!(code.bytes().is_err());
}

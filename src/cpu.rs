//! Sharp SM83 (LR35902) CPU core for the Nintendo Game Boy.
//!
//! This module implements the 8-bit processor, including:
//! - 8-bit registers (`A`, `B`, `C`, `D`, `E`, `H`, `L`) and flags register (`F`)
//! - 16-bit register pairs (`AF`, `BC`, `DE`, `HL`), Stack Pointer (`SP`), and Program Counter (`PC`)
//! - Complete 8-bit and 16-bit ALU operations (arithmetic, logic, BCD decimal adjustment)
//! - All 256 standard opcodes and 256 prefix-CB opcodes with instruction-level timing
//! - Hardware interrupt controller with priority servicing and HALT bug emulation

use crate::bus::Bus;

/// Represents the Sharp SM83 (LR35902) CPU of the Game Boy.
pub struct Cpu {
    pub a: u8, // Accumulator: primary register for arithmetic and logic results
    pub f: u8, // flags: Z (zero), N (subtraction), H (half-carry), C (carry)

    pub b: u8, // General purpose (often loop counter)
    pub c: u8, // General purpose (often I/O port offset)

    pub d: u8, // General purpose
    pub e: u8, // General purpose

    pub h: u8, // High byte of memory pointer
    pub l: u8, // Low byte of memory pointer

    pub sp: u16, // Stack Pointer
    pub pc: u16, // Program Counter

    pub ime: bool,    // Interrupt Master Enable (completely disables interrupts)
    pub halted: bool, // CPU halted state (for standby)
    pub halt_bug: bool,       // Glitch when HALT is executed with IME=false and pending interrupts
    pub ime_scheduled: u8,   // Delay counter for EI (interrupts enabled after the next instruction)
}

impl Cpu {
    /// Creates a new [`Cpu`] initialized to the standard DMG post-boot state.
    pub fn new() -> Self {
        Self {
            a: 0x01,
            f: 0xB0,
            b: 0x00,
            c: 0x13,
            d: 0x00,
            e: 0xD8,
            h: 0x01,
            l: 0x4D,
            sp: 0xFFFE,
            pc: 0x0100,
            ime: false,
            halted: false,
            halt_bug: false,
            ime_scheduled: 0,
        }
    }

    /// Gets the combined 16-bit AF register value.
    fn af(&self) -> u16 {
        ((self.a as u16) << 8) | (self.f as u16)
    }

    /// Sets the combined 16-bit AF register value.
    /// Note: The lower 4 bits of F are hardwired to zero in Game Boy hardware.
    fn set_af(&mut self, val: u16) {
        self.a = (val >> 8) as u8;
        self.f = (val as u8) & 0xF0;
    }

    /// Gets the combined 16-bit BC register value.
    fn bc(&self) -> u16 {
        ((self.b as u16) << 8) | (self.c as u16)
    }

    /// Sets the combined 16-bit BC register value.
    fn set_bc(&mut self, val: u16) {
        self.b = (val >> 8) as u8;
        self.c = val as u8;
    }

    /// Gets the combined 16-bit DE register value.
    fn de(&self) -> u16 {
        ((self.d as u16) << 8) | (self.e as u16)
    }

    /// Sets the combined 16-bit DE register value.
    fn set_de(&mut self, val: u16) {
        self.d = (val >> 8) as u8;
        self.e = val as u8;
    }

    /// Gets the combined 16-bit HL register value.
    fn hl(&self) -> u16 {
        ((self.h as u16) << 8) | (self.l as u16)
    }

    /// Sets the combined 16-bit HL register value.
    fn set_hl(&mut self, val: u16) {
        self.h = (val >> 8) as u8;
        self.l = val as u8;
    }

    /// Returns true if the Zero (Z) flag is set.
    fn flag_z(&self) -> bool {
        (self.f & 0x80) != 0
    }

    /// Sets or clears the Zero (Z) flag (Bit 7 of F).
    fn set_flag_z(&mut self, val: bool) {
        if val {
            self.f |= 0x80;
        } else {
            self.f &= !0x80;
        }
    }

    /// Returns true if the Subtraction (N) flag is set.
    fn flag_n(&self) -> bool {
        (self.f & 0x40) != 0
    }

    /// Sets or clears the Subtraction (N) flag (Bit 6 of F).
    fn set_flag_n(&mut self, val: bool) {
        if val {
            self.f |= 0x40;
        } else {
            self.f &= !0x40;
        }
    }

    /// Returns true if the Half-Carry (H) flag is set.
    fn flag_h(&self) -> bool {
        (self.f & 0x20) != 0
    }

    /// Sets or clears the Half-Carry (H) flag (Bit 5 of F).
    fn set_flag_h(&mut self, val: bool) {
        if val {
            self.f |= 0x20;
        } else {
            self.f &= !0x20;
        }
    }

    /// Returns true if the Carry (C) flag is set.
    fn flag_c(&self) -> bool {
        (self.f & 0x10) != 0
    }

    /// Sets or clears the Carry (C) flag (Bit 4 of F).
    fn set_flag_c(&mut self, val: bool) {
        if val {
            self.f |= 0x10;
        } else {
            self.f &= !0x10;
        }
    }

    /// Adds `val` to register A and updates the Z, N, H, and C flags.
    fn alu_add(&mut self, val: u8) {
        let res = self.a.wrapping_add(val);

        self.set_flag_z(res == 0); // set z to true if result is 0
        self.set_flag_n(false); // is not a subtraction

        // check overflow
        let carry = (self.a as u16 + val as u16) > 0xFF;
        self.set_flag_c(carry);

        // check half carry
        let half_carry = ((self.a & 0x0F) + (val & 0x0F)) > 0x0F;
        self.set_flag_h(half_carry);

        self.a = res;
    }

    /// Adds `val` plus the Carry flag to register A and updates the Z, N, H, and C flags.
    fn alu_adc(&mut self, val: u8) {
        let c = if self.flag_c() { 1 } else { 0 };
        let res = self.a.wrapping_add(val).wrapping_add(c);

        self.set_flag_z(res == 0);
        self.set_flag_n(false);

        self.set_flag_c((self.a as u16 + val as u16 + c as u16) > 0xFF);
        self.set_flag_h(((self.a & 0x0F) + (val & 0x0F) + c) > 0x0F);

        self.a = res;
    }

    /// Subtracts `val` from register A and updates the Z, N, H, and C flags.
    fn alu_sub(&mut self, val: u8) {
        let res = self.a.wrapping_sub(val);

        self.set_flag_z(res == 0);
        self.set_flag_n(true); // is a subtraction

        // check overflow
        let carry = (self.a as u16) < (val as u16);
        self.set_flag_c(carry);

        // check half carry
        let half_carry = (self.a & 0x0F) < ((val & 0x0F));
        self.set_flag_h(half_carry);

        self.a = res;
    }

    /// Subtracts `val` and the Carry flag from register A and updates the Z, N, H, and C flags.
    fn alu_sbc(&mut self, val: u8) {
        let c = if self.flag_c() { 1 } else { 0 };

        let res = self.a.wrapping_sub(val).wrapping_sub(c);

        self.set_flag_z(res == 0);
        self.set_flag_n(true);

        let carry = (self.a as u16) < (val as u16 + c as u16);
        self.set_flag_c(carry);

        let half_carry = (self.a & 0x0F) < ((val & 0x0F) + c);
        self.set_flag_h(half_carry);

        self.a = res;
    }

    /// Compares register A with `val` by calculating `A - val` and updating flags without modifying A.
    fn alu_cp(&mut self, val: u8) { // it's the same as sub, but without saving the result
        let res = self.a.wrapping_sub(val);

        self.set_flag_z(res == 0);
        self.set_flag_n(true);

        let carry = (self.a as u16) < (val as u16);
        self.set_flag_c(carry);

        let half_carry = (self.a & 0x0F) < ((val & 0x0F));
        self.set_flag_h(half_carry);
    }

    /// Performs bitwise AND between register A and `val`. Resets N and C, sets H to 1.
    fn alu_and(&mut self, val: u8) {
        self.a &= val;
        self.set_flag_z(self.a == 0);
        self.set_flag_n(false);
        self.set_flag_c(false);
        self.set_flag_h(true);
    }

    /// Performs bitwise OR between register A and `val`. Resets N, H, and C.
    fn alu_or(&mut self, val: u8) {
        self.a |= val;
        self.set_flag_z(self.a == 0);
        self.set_flag_n(false);
        self.set_flag_c(false);
        self.set_flag_h(false);
    }

    /// Performs bitwise XOR between register A and `val`. Resets N, H, and C.
    fn alu_xor(&mut self, val: u8) {
        self.a ^= val;
        self.set_flag_z(self.a == 0);
        self.set_flag_n(false);
        self.set_flag_c(false);
        self.set_flag_h(false);
    }

    /// Increments `val` by 1 and updates the Z, N, and H flags. Carry flag is preserved.
    fn alu_inc(&mut self, val: u8) -> u8 {
        let res = val.wrapping_add(1);
        self.set_flag_z(res == 0);
        self.set_flag_n(false);
        self.set_flag_h((val & 0x0F) == 0x0F);
        res
    }

    /// Decrements `val` by 1 and updates the Z, N, and H flags. Carry flag is preserved.
    fn alu_dec(&mut self, val: u8) -> u8 {
        let res = val.wrapping_sub(1);
        self.set_flag_z(res == 0);
        self.set_flag_n(true);
        self.set_flag_h((val & 0x0F) == 0x00);
        res
    }

    /// Fetches an 8-bit byte from memory at the current PC and advances PC by 1.
    /// If `halt_bug` is active, PC is not incremented (simulating the hardware bug where the next byte is fetched twice).
    fn fetch_byte(&mut self, bus: &Bus) -> u8 {
        let byte = bus.read_byte(self.pc);
        if self.halt_bug {
            self.halt_bug = false;
        } else {
            self.pc = self.pc.wrapping_add(1);
        }
        byte
    }

    /// Fetches a 16-bit word from memory at the current PC in Little-Endian format and advances PC by 2.
    fn fetch_word(&mut self, bus: &Bus) -> u16 {
        let low = self.fetch_byte(bus) as u16;
        let high = self.fetch_byte(bus) as u16;
        (high << 8) | low
    }

    /// Pushes a 16-bit word onto the stack (decrements SP by 2, writes Little-Endian word).
    fn push_word(&mut self, bus: &mut Bus, val: u16) {
        self.sp = self.sp.wrapping_sub(2);
        bus.write_word(self.sp, val);
    }

    /// Pops a 16-bit word from the stack (reads Little-Endian word from SP, increments SP by 2).
    fn pop_word(&mut self, bus: &Bus) -> u16 {
        let val = bus.read_word(self.sp);
        self.sp = self.sp.wrapping_add(2);
        val
    }

    /// Checks and services pending hardware interrupts according to their priority.
    fn handle_interrupts(&mut self, bus: &mut Bus) -> Option<u32> {
        let pending = bus.ie & bus.if_flag & 0x1F;

        if pending != 0 {self.halted = false;}

        if self.ime && pending != 0 {
            self.ime = false;
            self.push_word(bus, self.pc);

            // we use if and not match because we only want one and we have a priority
            if (pending & 0x01) != 0 {
                bus.if_flag &= !0x01; // VBlank serviced
                self.pc = 0x0040;
            } else if (pending & 0x02) != 0 {
                bus.if_flag &= !0x02; // LCD STAT serviced
                self.pc = 0x0048;
            } else if (pending & 0x04) != 0 {
                bus.if_flag &= !0x04; // Timer serviced
                self.pc = 0x0050;
            } else if (pending & 0x08) != 0 {
                bus.if_flag &= !0x08; // Serial serviced
                self.pc = 0x0058;
            } else if (pending & 0x10) != 0 {
                bus.if_flag &= !0x10; // Joypad serviced
                self.pc = 0x0060;
            }

            Some(20)
        } else {
            None
        }
    }

    /// Adds a 16-bit value to HL and updates H and C flags (Z flag is preserved, N is cleared).
    fn add_hl(&mut self, val: u16) {
        let hl = self.hl();
        let res = hl.wrapping_add(val);
        self.set_flag_n(false);
        self.set_flag_h(((hl & 0x0FFF) + (val & 0x0FFF)) > 0x0FFF);
        self.set_flag_c((hl as u32 + val as u32) > 0xFFFF);
        self.set_hl(res);
    }

    /// Decimal Adjust Accumulator (DAA): adjusts register A into Binary-Coded Decimal (BCD).
    fn daa(&mut self) {
        let mut adjust = 0;
        let mut carry = false;
        if self.flag_h() || (!self.flag_n() && (self.a & 0x0F) > 0x09) {
            adjust |= 0x06;
        }
        if self.flag_c() || (!self.flag_n() && self.a > 0x99) {
            adjust |= 0x60;
            carry = true;
        }
        if self.flag_n() {
            self.a = self.a.wrapping_sub(adjust);
        } else {
            self.a = self.a.wrapping_add(adjust);
        }
        self.set_flag_z(self.a == 0);
        self.set_flag_h(false);
        self.set_flag_c(carry);
    }

    /// Reads an 8-bit register or memory value `(HL)` using the 3-bit CB opcode register index:
    /// `0 = B`, `1 = C`, `2 = D`, `3 = E`, `4 = H`, `5 = L`, `6 = (HL)`, `7 = A`.
    fn get_reg_cb(&self, bus: &Bus, reg: u8) -> u8 {
        match reg {
            0 => self.b,
            1 => self.c,
            2 => self.d,
            3 => self.e,
            4 => self.h,
            5 => self.l,
            6 => bus.read_byte(self.hl()),
            7 => self.a,
            _ => unreachable!(),
        }
    }

    /// Writes an 8-bit value to a register or memory location `(HL)` using the 3-bit CB opcode register index:
    /// `0 = B`, `1 = C`, `2 = D`, `3 = E`, `4 = H`, `5 = L`, `6 = (HL)`, `7 = A`.
    fn set_reg_cb(&mut self, bus: &mut Bus, reg: u8, val: u8) {
        match reg {
            0 => self.b = val,
            1 => self.c = val,
            2 => self.d = val,
            3 => self.e = val,
            4 => self.h = val,
            5 => self.l = val,
            6 => bus.write_byte(self.hl(), val),
            7 => self.a = val,
            _ => unreachable!(),
        }
    }

    /// Executes a prefix 0xCB instruction and returns the T-cycles elapsed.
    fn execute_cb(&mut self, bus: &mut Bus) -> u32 {
        let cb_op = self.fetch_byte(bus);
        let reg_idx = cb_op & 0x07;
        let val = self.get_reg_cb(bus, reg_idx);

        let group = cb_op >> 6;
        let bit = (cb_op >> 3) & 0x07;

        match group {
            0b00 => {
                let res = match bit {
                    0 => {
                        // RLC: Rotate Left Circular
                        let c = (val & 0x80) != 0;
                        let res = (val << 1) | (if c { 1 } else { 0 });
                        self.set_flag_z(res == 0);
                        self.set_flag_n(false);
                        self.set_flag_h(false);
                        self.set_flag_c(c);
                        res
                    }
                    1 => {
                        // RRC: Rotate Right Circular
                        let c = (val & 0x01) != 0;
                        let res = (val >> 1) | (if c { 0x80 } else { 0 });
                        self.set_flag_z(res == 0);
                        self.set_flag_n(false);
                        self.set_flag_h(false);
                        self.set_flag_c(c);
                        res
                    }
                    2 => {
                        // RL: Rotate Left through Carry
                        let old_c = if self.flag_c() { 1 } else { 0 };
                        let new_c = (val & 0x80) != 0;
                        let res = (val << 1) | old_c;
                        self.set_flag_z(res == 0);
                        self.set_flag_n(false);
                        self.set_flag_h(false);
                        self.set_flag_c(new_c);
                        res
                    }
                    3 => {
                        // RR: Rotate Right through Carry
                        let old_c = if self.flag_c() { 0x80 } else { 0 };
                        let new_c = (val & 0x01) != 0;
                        let res = (val >> 1) | old_c;
                        self.set_flag_z(res == 0);
                        self.set_flag_n(false);
                        self.set_flag_h(false);
                        self.set_flag_c(new_c);
                        res
                    }
                    4 => {
                        // SLA: Shift Left Arithmetic
                        let c = (val & 0x80) != 0;
                        let res = val << 1;
                        self.set_flag_z(res == 0);
                        self.set_flag_n(false);
                        self.set_flag_h(false);
                        self.set_flag_c(c);
                        res
                    }
                    5 => {
                        // SRA: Shift Right Arithmetic
                        let c = (val & 0x01) != 0;
                        let res = (val >> 1) | (val & 0x80);
                        self.set_flag_z(res == 0);
                        self.set_flag_n(false);
                        self.set_flag_h(false);
                        self.set_flag_c(c);
                        res
                    }
                    6 => {
                        // SWAP: Swap upper and lower nibbles
                        let res = (val >> 4) | (val << 4);
                        self.set_flag_z(res == 0);
                        self.set_flag_n(false);
                        self.set_flag_h(false);
                        self.set_flag_c(false);
                        res
                    }
                    7 => {
                        // SRL: Shift Right Logical
                        let c = (val & 0x01) != 0;
                        let res = val >> 1;
                        self.set_flag_z(res == 0);
                        self.set_flag_n(false);
                        self.set_flag_h(false);
                        self.set_flag_c(c);
                        res
                    }
                    _ => unreachable!(),
                };
                self.set_reg_cb(bus, reg_idx, res);
                if reg_idx == 6 { 16 } else { 8 }
            }
            0b01 => {
                // BIT b, r: Test bit b
                self.set_flag_z((val & (1 << bit)) == 0);
                self.set_flag_n(false);
                self.set_flag_h(true);
                if reg_idx == 6 { 12 } else { 8 }
            }
            0b10 => {
                // RES b, r: Reset bit b
                let res = val & !(1 << bit);
                self.set_reg_cb(bus, reg_idx, res);
                if reg_idx == 6 { 16 } else { 8 }
            }
            0b11 => {
                // SET b, r: Set bit b
                let res = val | (1 << bit);
                self.set_reg_cb(bus, reg_idx, res);
                if reg_idx == 6 { 16 } else { 8 }
            }
            _ => unreachable!(),
        }
    }

    /// Executes a single CPU instruction or handles a pending interrupt, returning elapsed T-cycles.
    pub fn step(&mut self, bus: &mut Bus) -> u32 {
        if let Some(cycles) = self.handle_interrupts(bus) {
            return cycles;
        }

        // if the CPU is halted it waits 4 clock cycles
        if self.halted {
            return 4;
        }

        // FETCH: read the next instruction's OPCODE
        let opcode = self.fetch_byte(bus);

        // DECODE & EXECUTE
        let cycles = match opcode {
            0x00 => 4, // NOP: no operations

            // 0x01..0x0F
            0x01 => { let val = self.fetch_word(bus); self.set_bc(val); 12 } // LD BC, d16: Loads 16-bit immediate value into BC
            0x02 => { bus.write_byte(self.bc(), self.a); 8 } // LD [BC], A: Writes A to memory at address BC
            0x03 => { self.set_bc(self.bc().wrapping_add(1)); 8 } // INC BC: Increments 16-bit register BC
            0x04 => { self.b = self.alu_inc(self.b); 4 } // INC B: Increments register B
            0x05 => { self.b = self.alu_dec(self.b); 4 } // DEC B: Decrements register B
            0x06 => { self.b = self.fetch_byte(bus); 8 } // LD B, d8: Loads 8-bit immediate value into B
            0x07 => { // RLCA: Rotates A left (bit 7 into Carry and into bit 0)
                let c = (self.a & 0x80) != 0;
                self.a = (self.a << 1) | (if c { 1 } else { 0 });
                self.set_flag_z(false);
                self.set_flag_n(false);
                self.set_flag_h(false);
                self.set_flag_c(c);
                4
            }
            0x08 => { // LD [a16], SP: Writes the SP pointer to the 16-bit address
                let addr = self.fetch_word(bus);
                bus.write_word(addr, self.sp);
                20
            }
            0x09 => { self.add_hl(self.bc()); 8 } // ADD HL, BC: Adds BC to HL (16-bit)
            0x0A => { self.a = bus.read_byte(self.bc()); 8 } // LD A, [BC]: Reads from memory at address BC into A
            0x0B => { self.set_bc(self.bc().wrapping_sub(1)); 8 } // DEC BC: Decrements 16-bit register BC
            0x0C => { self.c = self.alu_inc(self.c); 4 } // INC C: Increments register C
            0x0D => { self.c = self.alu_dec(self.c); 4 } // DEC C: Decrements register C
            0x0E => { self.c = self.fetch_byte(bus); 8 } // LD C, d8: Loads 8-bit immediate value into C
            0x0F => { // RRCA: Rotates A right (bit 0 into Carry and into bit 7)
                let c = (self.a & 0x01) != 0;
                self.a = (self.a >> 1) | (if c { 0x80 } else { 0 });
                self.set_flag_z(false);
                self.set_flag_n(false);
                self.set_flag_h(false);
                self.set_flag_c(c);
                4
            }

            // 0x10..0x1F
            0x10 => { self.fetch_byte(bus); 4 } // STOP: Low-power standby mode
            0x11 => { let val = self.fetch_word(bus); self.set_de(val); 12 } // LD DE, d16: Loads 16-bit immediate value into DE
            0x12 => { bus.write_byte(self.de(), self.a); 8 } // LD [DE], A: Writes A to memory at address DE
            0x13 => { self.set_de(self.de().wrapping_add(1)); 8 } // INC DE: Increments 16-bit register DE
            0x14 => { self.d = self.alu_inc(self.d); 4 } // INC D: Increments register D
            0x15 => { self.d = self.alu_dec(self.d); 4 } // DEC D: Decrements register D
            0x16 => { self.d = self.fetch_byte(bus); 8 } // LD D, d8: Loads 8-bit immediate value into D
            0x17 => { // RLA: Rotates A left through the Carry flag
                let old_c = if self.flag_c() { 1 } else { 0 };
                let new_c = (self.a & 0x80) != 0;
                self.a = (self.a << 1) | old_c;
                self.set_flag_z(false);
                self.set_flag_n(false);
                self.set_flag_h(false);
                self.set_flag_c(new_c);
                4
            }
            0x18 => { // JR r8: Unconditional relative jump with signed relative offset
                let offset = self.fetch_byte(bus) as i8;
                self.pc = self.pc.wrapping_add(offset as i16 as u16);
                12
            }
            0x19 => { self.add_hl(self.de()); 8 } // ADD HL, DE: Adds DE to HL (16-bit)
            0x1A => { self.a = bus.read_byte(self.de()); 8 } // LD A, [DE]: Reads from memory at address DE into A
            0x1B => { self.set_de(self.de().wrapping_sub(1)); 8 } // DEC DE: Decrements 16-bit register DE
            0x1C => { self.e = self.alu_inc(self.e); 4 } // INC E: Increments register E
            0x1D => { self.e = self.alu_dec(self.e); 4 } // DEC E: Decrements register E
            0x1E => { self.e = self.fetch_byte(bus); 8 } // LD E, d8: Loads 8-bit immediate value into E
            0x1F => { // RRA: Rotates A right through the Carry flag
                let old_c = if self.flag_c() { 0x80 } else { 0 };
                let new_c = (self.a & 0x01) != 0;
                self.a = (self.a >> 1) | old_c;
                self.set_flag_z(false);
                self.set_flag_n(false);
                self.set_flag_h(false);
                self.set_flag_c(new_c);
                4
            }

            // 0x20..0x2F
            0x20 => { // JR NZ, r8: Relative jump if the Z flag is false
                let offset = self.fetch_byte(bus) as i8;
                if !self.flag_z() {
                    self.pc = self.pc.wrapping_add(offset as i16 as u16);
                    12
                } else {
                    8
                }
            }
            0x21 => { let val = self.fetch_word(bus); self.set_hl(val); 12 } // LD HL, d16: Loads 16-bit immediate value into HL
            0x22 => { // LD [HL+], A: Writes A to [HL] and increments HL
                let hl = self.hl();
                bus.write_byte(hl, self.a);
                self.set_hl(hl.wrapping_add(1));
                8
            }
            0x23 => { self.set_hl(self.hl().wrapping_add(1)); 8 } // INC HL: Increments 16-bit register HL
            0x24 => { self.h = self.alu_inc(self.h); 4 } // INC H: Increments register H
            0x25 => { self.h = self.alu_dec(self.h); 4 } // DEC H: Decrements register H
            0x26 => { self.h = self.fetch_byte(bus); 8 } // LD H, d8: Loads 8-bit immediate value into H
            0x27 => { self.daa(); 4 } // DAA: Decimal adjustment for BCD digits in A
            0x28 => { // JR Z, r8: Relative jump if the Z flag is true
                let offset = self.fetch_byte(bus) as i8;
                if self.flag_z() {
                    self.pc = self.pc.wrapping_add(offset as i16 as u16);
                    12
                } else {
                    8
                }
            }
            0x29 => { self.add_hl(self.hl()); 8 } // ADD HL, HL: Adds HL to HL (16-bit)
            0x2A => { // LD A, [HL+]: Reads from [HL] into A and increments HL
                let hl = self.hl();
                self.a = bus.read_byte(hl);
                self.set_hl(hl.wrapping_add(1));
                8
            }
            0x2B => { self.set_hl(self.hl().wrapping_sub(1)); 8 } // DEC HL: Decrements 16-bit register HL
            0x2C => { self.l = self.alu_inc(self.l); 4 } // INC L: Increments register L
            0x2D => { self.l = self.alu_dec(self.l); 4 } // DEC L: Decrements register L
            0x2E => { self.l = self.fetch_byte(bus); 8 } // LD L, d8: Loads 8-bit immediate value into L
            0x2F => { // CPL: Inverts the bits of A (1's complement)
                self.a = !self.a;
                self.set_flag_n(true);
                self.set_flag_h(true);
                4
            }

            // 0x30..0x3F
            0x30 => { // JR NC, r8: Relative jump if Carry is false
                let offset = self.fetch_byte(bus) as i8;
                if !self.flag_c() {
                    self.pc = self.pc.wrapping_add(offset as i16 as u16);
                    12
                } else {
                    8
                }
            }
            0x31 => { self.sp = self.fetch_word(bus); 12 } // LD SP, d16: Loads 16-bit immediate value into the Stack Pointer
            0x32 => { // LD [HL-], A: Writes A to [HL] and decrements HL
                let hl = self.hl();
                bus.write_byte(hl, self.a);
                self.set_hl(hl.wrapping_sub(1));
                8
            }
            0x33 => { self.sp = self.sp.wrapping_add(1); 8 } // INC SP: Increments 16-bit Stack Pointer
            0x34 => { // INC [HL]: Increments the byte in memory pointed to by HL
                let hl = self.hl();
                let val = self.alu_inc(bus.read_byte(hl));
                bus.write_byte(hl, val);
                12
            }
            0x35 => { // DEC [HL]: Decrements the byte in memory pointed to by HL
                let hl = self.hl();
                let val = self.alu_dec(bus.read_byte(hl));
                bus.write_byte(hl, val);
                12
            }
            0x36 => { // LD [HL], d8: Writes 8-bit immediate value to address HL
                let val = self.fetch_byte(bus);
                bus.write_byte(self.hl(), val);
                12
            }
            0x37 => { // SCF: Sets the Carry flag to true
                self.set_flag_n(false);
                self.set_flag_h(false);
                self.set_flag_c(true);
                4
            }
            0x38 => { // JR C, r8: Relative jump if Carry is true
                let offset = self.fetch_byte(bus) as i8;
                if self.flag_c() {
                    self.pc = self.pc.wrapping_add(offset as i16 as u16);
                    12
                } else {
                    8
                }
            }
            0x39 => { self.add_hl(self.sp); 8 } // ADD HL, SP: Adds the Stack Pointer to HL
            0x3A => { // LD A, [HL-]: Reads from [HL] into A and decrements HL
                let hl = self.hl();
                self.a = bus.read_byte(hl);
                self.set_hl(hl.wrapping_sub(1));
                8
            }
            0x3B => { self.sp = self.sp.wrapping_sub(1); 8 } // DEC SP: Decrements 16-bit Stack Pointer
            0x3C => { self.a = self.alu_inc(self.a); 4 } // INC A: Increments register A
            0x3D => { self.a = self.alu_dec(self.a); 4 } // DEC A: Decrements register A
            0x3E => { self.a = self.fetch_byte(bus); 8 } // LD A, d8: Loads 8-bit immediate value into A
            0x3F => { // CCF: Inverts the value of the Carry flag
                let c = self.flag_c();
                self.set_flag_n(false);
                self.set_flag_h(false);
                self.set_flag_c(!c);
                4
            }

            // 8-bit register transfers (LD r, r') 0x40..0x7F
            0x40 => 4, // LD B, B: Copies B into B
            0x41 => { self.b = self.c; 4 } // LD B, C: Copies C into B
            0x42 => { self.b = self.d; 4 } // LD B, D: Copies D into B
            0x43 => { self.b = self.e; 4 } // LD B, E: Copies E into B
            0x44 => { self.b = self.h; 4 } // LD B, H: Copies H into B
            0x45 => { self.b = self.l; 4 } // LD B, L: Copies L into B
            0x46 => { self.b = bus.read_byte(self.hl()); 8 } // LD B, [HL]: Loads from memory at address HL into B
            0x47 => { self.b = self.a; 4 } // LD B, A: Copies A into B

            0x48 => { self.c = self.b; 4 } // LD C, B: Copies B into C
            0x49 => 4, // LD C, C: Copies C into C
            0x4A => { self.c = self.d; 4 } // LD C, D: Copies D into C
            0x4B => { self.c = self.e; 4 } // LD C, E: Copies E into C
            0x4C => { self.c = self.h; 4 } // LD C, H: Copies H into C
            0x4D => { self.c = self.l; 4 } // LD C, L: Copies L into C
            0x4E => { self.c = bus.read_byte(self.hl()); 8 } // LD C, [HL]: Loads from memory at address HL into C
            0x4F => { self.c = self.a; 4 } // LD C, A: Copies A into C

            0x50 => { self.d = self.b; 4 } // LD D, B: Copies B into D
            0x51 => { self.d = self.c; 4 } // LD D, C: Copies C into D
            0x52 => 4, // LD D, D: Copies D into D
            0x53 => { self.d = self.e; 4 } // LD D, E: Copies E into D
            0x54 => { self.d = self.h; 4 } // LD D, H: Copies H into D
            0x55 => { self.d = self.l; 4 } // LD D, L: Copies L into D
            0x56 => { self.d = bus.read_byte(self.hl()); 8 } // LD D, [HL]: Loads from memory at address HL into D
            0x57 => { self.d = self.a; 4 } // LD D, A: Copies A into D

            0x58 => { self.e = self.b; 4 } // LD E, B: Copies B into E
            0x59 => { self.e = self.c; 4 } // LD E, C: Copies C into E
            0x5A => { self.e = self.d; 4 } // LD E, D: Copies D into E
            0x5B => 4, // LD E, E: Copies E into E
            0x5C => { self.e = self.h; 4 } // LD E, H: Copies H into E
            0x5D => { self.e = self.l; 4 } // LD E, L: Copies L into E
            0x5E => { self.e = bus.read_byte(self.hl()); 8 } // LD E, [HL]: Loads from memory at address HL into E
            0x5F => { self.e = self.a; 4 } // LD E, A: Copies A into E

            0x60 => { self.h = self.b; 4 } // LD H, B: Copies B into H
            0x61 => { self.h = self.c; 4 } // LD H, C: Copies C into H
            0x62 => { self.h = self.d; 4 } // LD H, D: Copies D into H
            0x63 => { self.h = self.e; 4 } // LD H, E: Copies E into H
            0x64 => 4, // LD H, H: Copies H into H
            0x65 => { self.h = self.l; 4 } // LD H, L: Copies L into H
            0x66 => { self.h = bus.read_byte(self.hl()); 8 } // LD H, [HL]: Loads from memory at address HL into H
            0x67 => { self.h = self.a; 4 } // LD H, A: Copies A into H

            0x68 => { self.l = self.b; 4 } // LD L, B: Copies B into L
            0x69 => { self.l = self.c; 4 } // LD L, C: Copies C into L
            0x6A => { self.l = self.d; 4 } // LD L, D: Copies D into L
            0x6B => { self.l = self.e; 4 } // LD L, E: Copies E into L
            0x6C => { self.l = self.h; 4 } // LD L, H: Copies H into L
            0x6D => 4, // LD L, L: Copies L into L
            0x6E => { self.l = bus.read_byte(self.hl()); 8 } // LD L, [HL]: Loads from memory at address HL into L
            0x6F => { self.l = self.a; 4 } // LD L, A: Copies A into L

            0x70 => { bus.write_byte(self.hl(), self.b); 8 } // LD [HL], B: Writes B to memory at address HL
            0x71 => { bus.write_byte(self.hl(), self.c); 8 } // LD [HL], C: Writes C to memory at address HL
            0x72 => { bus.write_byte(self.hl(), self.d); 8 } // LD [HL], D: Writes D to memory at address HL
            0x73 => { bus.write_byte(self.hl(), self.e); 8 } // LD [HL], E: Writes E to memory at address HL
            0x74 => { bus.write_byte(self.hl(), self.h); 8 } // LD [HL], H: Writes H to memory at address HL
            0x75 => { bus.write_byte(self.hl(), self.l); 8 } // LD [HL], L: Writes L to memory at address HL
            0x76 => { // HALT: Puts the CPU on hold until an interrupt
                if !self.ime && (bus.ie & bus.if_flag & 0x1F) != 0 {
                    self.halt_bug = true;
                } else {
                    self.halted = true;
                }
                4
            }
            0x77 => { bus.write_byte(self.hl(), self.a); 8 } // LD [HL], A: Writes A to memory at address HL

            0x78 => { self.a = self.b; 4 } // LD A, B: Copies B into A
            0x79 => { self.a = self.c; 4 } // LD A, C: Copies C into A
            0x7A => { self.a = self.d; 4 } // LD A, D: Copies D into A
            0x7B => { self.a = self.e; 4 } // LD A, E: Copies E into A
            0x7C => { self.a = self.h; 4 } // LD A, H: Copies H into A
            0x7D => { self.a = self.l; 4 } // LD A, L: Copies L into A
            0x7E => { self.a = bus.read_byte(self.hl()); 8 } // LD A, [HL]: Loads from memory at address HL into A
            0x7F => 4, // LD A, A: Copies A into A

            // 8-bit ALU operations with registers or [HL] 0x80..0xBF
            0x80 => { self.alu_add(self.b); 4 } // ADD A, B: Adds B to A
            0x81 => { self.alu_add(self.c); 4 } // ADD A, C: Adds C to A
            0x82 => { self.alu_add(self.d); 4 } // ADD A, D: Adds D to A
            0x83 => { self.alu_add(self.e); 4 } // ADD A, E: Adds E to A
            0x84 => { self.alu_add(self.h); 4 } // ADD A, H: Adds H to A
            0x85 => { self.alu_add(self.l); 4 } // ADD A, L: Adds L to A
            0x86 => { let val = bus.read_byte(self.hl()); self.alu_add(val); 8 } // ADD A, [HL]: Adds the byte in [HL] to A
            0x87 => { self.alu_add(self.a); 4 } // ADD A, A: Adds A to A

            0x88 => { self.alu_adc(self.b); 4 } // ADC A, B: Adds B and the Carry to A
            0x89 => { self.alu_adc(self.c); 4 } // ADC A, C: Adds C and the Carry to A
            0x8A => { self.alu_adc(self.d); 4 } // ADC A, D: Adds D and the Carry to A
            0x8B => { self.alu_adc(self.e); 4 } // ADC A, E: Adds E and the Carry to A
            0x8C => { self.alu_adc(self.h); 4 } // ADC A, H: Adds H and the Carry to A
            0x8D => { self.alu_adc(self.l); 4 } // ADC A, L: Adds L and the Carry to A
            0x8E => { let val = bus.read_byte(self.hl()); self.alu_adc(val); 8 } // ADC A, [HL]: Adds [HL] and the Carry to A
            0x8F => { self.alu_adc(self.a); 4 } // ADC A, A: Adds A and the Carry to A

            0x90 => { self.alu_sub(self.b); 4 } // SUB B: Subtracts B from A
            0x91 => { self.alu_sub(self.c); 4 } // SUB C: Subtracts C from A
            0x92 => { self.alu_sub(self.d); 4 } // SUB D: Subtracts D from A
            0x93 => { self.alu_sub(self.e); 4 } // SUB E: Subtracts E from A
            0x94 => { self.alu_sub(self.h); 4 } // SUB H: Subtracts H from A
            0x95 => { self.alu_sub(self.l); 4 } // SUB L: Subtracts L from A
            0x96 => { let val = bus.read_byte(self.hl()); self.alu_sub(val); 8 } // SUB [HL]: Subtracts the byte in [HL] from A
            0x97 => { self.alu_sub(self.a); 4 } // SUB A: Subtracts A from A (A = 0)

            0x98 => { self.alu_sbc(self.b); 4 } // SBC A, B: Subtracts B and the Carry from A
            0x99 => { self.alu_sbc(self.c); 4 } // SBC A, C: Subtracts C and the Carry from A
            0x9A => { self.alu_sbc(self.d); 4 } // SBC A, D: Subtracts D and the Carry from A
            0x9B => { self.alu_sbc(self.e); 4 } // SBC A, E: Subtracts E and the Carry from A
            0x9C => { self.alu_sbc(self.h); 4 } // SBC A, H: Subtracts H and the Carry from A
            0x9D => { self.alu_sbc(self.l); 4 } // SBC A, L: Subtracts L and the Carry from A
            0x9E => { let val = bus.read_byte(self.hl()); self.alu_sbc(val); 8 } // SBC A, [HL]: Subtracts [HL] and the Carry from A
            0x9F => { self.alu_sbc(self.a); 4 } // SBC A, A: Subtracts A and the Carry from A

            0xA0 => { self.alu_and(self.b); 4 } // AND B: Bitwise logical AND between A and B
            0xA1 => { self.alu_and(self.c); 4 } // AND C: Bitwise logical AND between A and C
            0xA2 => { self.alu_and(self.d); 4 } // AND D: Bitwise logical AND between A and D
            0xA3 => { self.alu_and(self.e); 4 } // AND E: Bitwise logical AND between A and E
            0xA4 => { self.alu_and(self.h); 4 } // AND H: Bitwise logical AND between A and H
            0xA5 => { self.alu_and(self.l); 4 } // AND L: Bitwise logical AND between A and L
            0xA6 => { let val = bus.read_byte(self.hl()); self.alu_and(val); 8 } // AND [HL]: Bitwise logical AND between A and [HL]
            0xA7 => { self.alu_and(self.a); 4 } // AND A: Bitwise logical AND between A and A

            0xA8 => { self.alu_xor(self.b); 4 } // XOR B: Bitwise logical XOR between A and B
            0xA9 => { self.alu_xor(self.c); 4 } // XOR C: Bitwise logical XOR between A and C
            0xAA => { self.alu_xor(self.d); 4 } // XOR D: Bitwise logical XOR between A and D
            0xAB => { self.alu_xor(self.e); 4 } // XOR E: Bitwise logical XOR between A and E
            0xAC => { self.alu_xor(self.h); 4 } // XOR H: Bitwise logical XOR between A and H
            0xAD => { self.alu_xor(self.l); 4 } // XOR L: Bitwise logical XOR between A and L
            0xAE => { let val = bus.read_byte(self.hl()); self.alu_xor(val); 8 } // XOR [HL]: Bitwise logical XOR between A and [HL]
            0xAF => { self.alu_xor(self.a); 4 } // XOR A: Bitwise logical XOR between A and A (A = 0)

            0xB0 => { self.alu_or(self.b); 4 } // OR B: Bitwise logical OR between A and B
            0xB1 => { self.alu_or(self.c); 4 } // OR C: Bitwise logical OR between A and C
            0xB2 => { self.alu_or(self.d); 4 } // OR D: Bitwise logical OR between A and D
            0xB3 => { self.alu_or(self.e); 4 } // OR E: Bitwise logical OR between A and E
            0xB4 => { self.alu_or(self.h); 4 } // OR H: Bitwise logical OR between A and H
            0xB5 => { self.alu_or(self.l); 4 } // OR L: Bitwise logical OR between A and L
            0xB6 => { let val = bus.read_byte(self.hl()); self.alu_or(val); 8 } // OR [HL]: Bitwise logical OR between A and [HL]
            0xB7 => { self.alu_or(self.a); 4 } // OR A: Bitwise logical OR between A and A

            0xB8 => { self.alu_cp(self.b); 4 } // CP B: Compares A with B
            0xB9 => { self.alu_cp(self.c); 4 } // CP C: Compares A with C
            0xBA => { self.alu_cp(self.d); 4 } // CP D: Compares A with D
            0xBB => { self.alu_cp(self.e); 4 } // CP E: Compares A with E
            0xBC => { self.alu_cp(self.h); 4 } // CP H: Compares A with H
            0xBD => { self.alu_cp(self.l); 4 } // CP L: Compares A with L
            0xBE => { let val = bus.read_byte(self.hl()); self.alu_cp(val); 8 } // CP [HL]: Compares A with the byte in [HL]
            0xBF => { self.alu_cp(self.a); 4 } // CP A: Compares A with A

            // Jumps, function calls, returns and stack 0xC0..0xFF
            0xC0 => { // RET NZ: Returns from function if the Z flag is false
                if !self.flag_z() {
                    self.pc = self.pop_word(bus);
                    20
                } else {
                    8
                }
            }
            0xC1 => { let val = self.pop_word(bus); self.set_bc(val); 12 } // POP BC: Pops from the stack into BC
            0xC2 => { // JP NZ, a16: Jumps to address if the Z flag is false
                let addr = self.fetch_word(bus);
                if !self.flag_z() {
                    self.pc = addr;
                    16
                } else {
                    12
                }
            }
            0xC3 => { self.pc = self.fetch_word(bus); 16 } // JP a16: Unconditional jump to 16-bit address
            0xC4 => { // CALL NZ, a16: Calls subroutine if the Z flag is false
                let addr = self.fetch_word(bus);
                if !self.flag_z() {
                    self.push_word(bus, self.pc);
                    self.pc = addr;
                    24
                } else {
                    12
                }
            }
            0xC5 => { self.push_word(bus, self.bc()); 16 } // PUSH BC: Pushes BC onto the stack
            0xC6 => { let val = self.fetch_byte(bus); self.alu_add(val); 8 } // ADD A, d8: Adds 8-bit immediate value to A
            0xC7 => { self.push_word(bus, self.pc); self.pc = 0x0000; 16 } // RST 00h: Restart jumping to address 0x0000
            0xC8 => { // RET Z: Returns from function if the Z flag is true
                if self.flag_z() {
                    self.pc = self.pop_word(bus);
                    20
                } else {
                    8
                }
            }
            0xC9 => { self.pc = self.pop_word(bus); 16 } // RET: Unconditional return from subroutine
            0xCA => { // JP Z, a16: Jumps to address if the Z flag is true
                let addr = self.fetch_word(bus);
                if self.flag_z() {
                    self.pc = addr;
                    16
                } else {
                    12
                }
            }
            0xCB => self.execute_cb(bus), // PREFIX CB: Single-bit, shift and rotate instructions
            0xCC => { // CALL Z, a16: Calls subroutine if the Z flag is true
                let addr = self.fetch_word(bus);
                if self.flag_z() {
                    self.push_word(bus, self.pc);
                    self.pc = addr;
                    24
                } else {
                    12
                }
            }
            0xCD => { // CALL a16: Calls subroutine saving the PC on the stack
                let addr = self.fetch_word(bus);
                self.push_word(bus, self.pc);
                self.pc = addr;
                24
            }
            0xCE => { let val = self.fetch_byte(bus); self.alu_adc(val); 8 } // ADC A, d8: Adds immediate value and Carry to A
            0xCF => { self.push_word(bus, self.pc); self.pc = 0x0008; 16 } // RST 08h: Restart jumping to address 0x0008

            0xD0 => { // RET NC: Returns from function if Carry is false
                if !self.flag_c() {
                    self.pc = self.pop_word(bus);
                    20
                } else {
                    8
                }
            }
            0xD1 => { let val = self.pop_word(bus); self.set_de(val); 12 } // POP DE: Pops from the stack into DE
            0xD2 => { // JP NC, a16: Jumps to address if Carry is false
                let addr = self.fetch_word(bus);
                if !self.flag_c() {
                    self.pc = addr;
                    16
                } else {
                    12
                }
            }
            0xD4 => { // CALL NC, a16: Calls subroutine if Carry is false
                let addr = self.fetch_word(bus);
                if !self.flag_c() {
                    self.push_word(bus, self.pc);
                    self.pc = addr;
                    24
                } else {
                    12
                }
            }
            0xD5 => { self.push_word(bus, self.de()); 16 } // PUSH DE: Pushes DE onto the stack
            0xD6 => { let val = self.fetch_byte(bus); self.alu_sub(val); 8 } // SUB d8: Subtracts 8-bit immediate value from A
            0xD7 => { self.push_word(bus, self.pc); self.pc = 0x0010; 16 } // RST 10h: Restart jumping to address 0x0010
            0xD8 => { // RET C: Returns from function if Carry is true
                if self.flag_c() {
                    self.pc = self.pop_word(bus);
                    20
                } else {
                    8
                }
            }
            0xD9 => { // RETI: Returns from interrupt and re-enables interrupts (IME = true)
                self.pc = self.pop_word(bus);
                self.ime = true;
                16
            }
            0xDA => { // JP C, a16: Jumps to address if Carry is true
                let addr = self.fetch_word(bus);
                if self.flag_c() {
                    self.pc = addr;
                    16
                } else {
                    12
                }
            }
            0xDC => { // CALL C, a16: Calls subroutine if Carry is true
                let addr = self.fetch_word(bus);
                if self.flag_c() {
                    self.push_word(bus, self.pc);
                    self.pc = addr;
                    24
                } else {
                    12
                }
            }
            0xDE => { let val = self.fetch_byte(bus); self.alu_sbc(val); 8 } // SBC A, d8: Subtracts immediate value and Carry from A
            0xDF => { self.push_word(bus, self.pc); self.pc = 0x0018; 16 } // RST 18h: Restart jumping to address 0x0018

            0xE0 => { // LDH [a8], A: Writes A to the fast I/O area (0xFF00 + a8)
                let offset = self.fetch_byte(bus) as u16;
                bus.write_byte(0xFF00 + offset, self.a);
                12
            }
            0xE1 => { let val = self.pop_word(bus); self.set_hl(val); 12 } // POP HL: Pops from the stack into HL
            0xE2 => { // LD [C], A: Writes A to the fast I/O area (0xFF00 + C)
                bus.write_byte(0xFF00 + self.c as u16, self.a);
                8
            }
            0xE5 => { self.push_word(bus, self.hl()); 16 } // PUSH HL: Pushes HL onto the stack
            0xE6 => { let val = self.fetch_byte(bus); self.alu_and(val); 8 } // AND d8: Logical AND between A and 8-bit immediate value
            0xE7 => { self.push_word(bus, self.pc); self.pc = 0x0020; 16 } // RST 20h: Restart jumping to address 0x0020
            0xE8 => { // ADD SP, r8: Adds signed relative offset to the Stack Pointer
                let e = self.fetch_byte(bus) as i8;
                self.set_flag_z(false);
                self.set_flag_n(false);
                self.set_flag_h(((self.sp & 0x0F) + (e as u8 as u16 & 0x0F)) > 0x0F);
                self.set_flag_c(((self.sp & 0xFF) + (e as u8 as u16)) > 0xFF);
                self.sp = self.sp.wrapping_add(e as i16 as u16);
                16
            }
            0xE9 => { self.pc = self.hl(); 4 } // JP HL: Jumps to the address contained in register HL
            0xEA => { // LD [a16], A: Writes A to memory at the 16-bit address
                let addr = self.fetch_word(bus);
                bus.write_byte(addr, self.a);
                16
            }
            0xEE => { let val = self.fetch_byte(bus); self.alu_xor(val); 8 } // XOR d8: Logical XOR between A and 8-bit immediate value
            0xEF => { self.push_word(bus, self.pc); self.pc = 0x0028; 16 } // RST 28h: Restart jumping to address 0x0028

            0xF0 => { // LDH A, [a8]: Reads from the fast I/O area (0xFF00 + a8) into A
                let offset = self.fetch_byte(bus) as u16;
                self.a = bus.read_byte(0xFF00 + offset);
                12
            }
            0xF1 => { let val = self.pop_word(bus); self.set_af(val); 12 } // POP AF: Pops from the stack into AF (low bits of F cleared)
            0xF2 => { // LD A, [C]: Reads from the fast I/O area (0xFF00 + C) into A
                self.a = bus.read_byte(0xFF00 + self.c as u16);
                8
            }
            0xF3 => { self.ime = false; self.ime_scheduled = 0; 4 } // DI: Globally disables interrupts immediately
            0xF5 => { self.push_word(bus, self.af()); 16 } // PUSH AF: Pushes AF onto the stack
            0xF6 => { let val = self.fetch_byte(bus); self.alu_or(val); 8 } // OR d8: Logical OR between A and 8-bit immediate value
            0xF7 => { self.push_word(bus, self.pc); self.pc = 0x0030; 16 } // RST 30h: Restart jumping to address 0x0030
            0xF8 => { // LD HL, SP+r8: Computes SP + signed relative offset and loads it into HL
                let e = self.fetch_byte(bus) as i8;
                self.set_flag_z(false);
                self.set_flag_n(false);
                self.set_flag_h(((self.sp & 0x0F) + (e as u8 as u16 & 0x0F)) > 0x0F);
                self.set_flag_c(((self.sp & 0xFF) + (e as u8 as u16)) > 0xFF);
                self.set_hl(self.sp.wrapping_add(e as i16 as u16));
                12
            }
            0xF9 => { self.sp = self.hl(); 8 } // LD SP, HL: Loads the value of HL into the Stack Pointer
            0xFA => { // LD A, [a16]: Reads from memory at the 16-bit address into A
                let addr = self.fetch_word(bus);
                self.a = bus.read_byte(addr);
                16
            }
            0xFB => { self.ime_scheduled = 2; 4 } // EI: Enables interrupts with a one-instruction delay
            0xFE => { let val = self.fetch_byte(bus); self.alu_cp(val); 8 } // CP d8: Compares A with 8-bit immediate value
            0xFF => { self.push_word(bus, self.pc); self.pc = 0x0038; 16 } // RST 38h: Restart jumping to address 0x0038

            // Illegal opcodes: instructions not present in the ISA of the Sharp SM83 (DMG)
            0xD3 | 0xDB | 0xDD | 0xE3 | 0xE4 | 0xEB | 0xEC | 0xED | 0xF4 | 0xFC | 0xFD => {
                panic!("Invalid DMG opcode: {:#04X} at PC: {:#06X}", opcode, self.pc.wrapping_sub(1));
            }
        };

        if self.ime_scheduled > 0 {
            self.ime_scheduled -= 1;
            if self.ime_scheduled == 0 {
                self.ime = true;
            }
        }

        cycles
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_initial_post_boot_state() {
        let cpu = Cpu::new();
        assert_eq!(cpu.a, 0x01);
        assert_eq!(cpu.f, 0xB0);
        assert_eq!(cpu.af(), 0x01B0);
        assert_eq!(cpu.bc(), 0x0013);
        assert_eq!(cpu.de(), 0x00D8);
        assert_eq!(cpu.hl(), 0x014D);
        assert_eq!(cpu.sp, 0xFFFE);
        assert_eq!(cpu.pc, 0x0100);

        assert!(cpu.flag_z());
        assert!(!cpu.flag_n());
        assert!(cpu.flag_h());
        assert!(cpu.flag_c());
    }

    #[test]
    fn test_flags_individual_set() {
        let mut cpu = Cpu::new();
        cpu.f = 0x00;

        cpu.set_flag_z(true);
        assert!(cpu.flag_z());
        assert_eq!(cpu.f, 0x80);

        cpu.set_flag_n(true);
        assert!(cpu.flag_n());
        assert_eq!(cpu.f, 0xC0);

        cpu.set_flag_h(true);
        assert!(cpu.flag_h());
        assert_eq!(cpu.f, 0xE0);

        cpu.set_flag_c(true);
        assert!(cpu.flag_c());
        assert_eq!(cpu.f, 0xF0);

        cpu.set_flag_z(false);
        assert!(!cpu.flag_z());
        assert_eq!(cpu.f, 0x70);
    }

    #[test]
    fn test_set_af_masks_lower_nibble() {
        let mut cpu = Cpu::new();
        cpu.set_af(0x123F); // F's 4 lower bits must be 0x0F
        assert_eq!(cpu.af(), 0x1230); // they must be set to 0x30!
    }

    #[test]
    fn test_alu_add_and_adc() {
        let mut cpu = Cpu::new();
        cpu.a = 0x0F;
        cpu.alu_add(0x01);
        assert_eq!(cpu.a, 0x10);
        assert!(!cpu.flag_z());
        assert!(!cpu.flag_n());
        assert!(cpu.flag_h());
        assert!(!cpu.flag_c());

        // ADC with carry set
        cpu.set_flag_c(true);
        cpu.a = 0x00;
        cpu.alu_adc(0x00);
        assert_eq!(cpu.a, 0x01);
        assert!(!cpu.flag_z());
        assert!(!cpu.flag_c());
    }

    #[test]
    fn test_alu_sub_sbc_and_cp() {
        let mut cpu = Cpu::new();
        cpu.a = 0x10;
        cpu.alu_sub(0x10);
        assert_eq!(cpu.a, 0x00);
        assert!(cpu.flag_z());
        assert!(cpu.flag_n());
        assert!(!cpu.flag_h());
        assert!(!cpu.flag_c());

        // Underflow / Borrow (3 - 5)
        cpu.a = 0x03;
        cpu.alu_sub(0x05);
        assert_eq!(cpu.a, 0xFE); // 254
        assert!(!cpu.flag_z());
        assert!(cpu.flag_n());
        assert!(cpu.flag_h()); // 3 < 5
        assert!(cpu.flag_c()); // 3 < 5 (borrow)

        // CP does not change A
        cpu.a = 0x42;
        cpu.alu_cp(0x42);
        assert_eq!(cpu.a, 0x42);
        assert!(cpu.flag_z());
        assert!(cpu.flag_n());
    }

    #[test]
    fn test_alu_bitwise_ops() {
        let mut cpu = Cpu::new();
        cpu.a = 0x0F;
        cpu.alu_and(0xF0);
        assert_eq!(cpu.a, 0x00);
        assert!(cpu.flag_z());
        assert!(!cpu.flag_n());
        assert!(cpu.flag_h()); // AND always sets H to 1!
        assert!(!cpu.flag_c());

        cpu.a = 0xAA;
        cpu.alu_xor(0xAA);
        assert_eq!(cpu.a, 0x00);
        assert!(cpu.flag_z());

        cpu.a = 0x0F;
        cpu.alu_or(0xF0);
        assert_eq!(cpu.a, 0xFF);
        assert!(!cpu.flag_z());
    }

    #[test]
    fn test_alu_inc_and_dec() {
        let mut cpu = Cpu::new();
        cpu.set_flag_c(true); // Carry should NOT be touched by inc/dec

        let res = cpu.alu_inc(0x0F);
        assert_eq!(res, 0x10);
        assert!(!cpu.flag_z());
        assert!(!cpu.flag_n());
        assert!(cpu.flag_h());
        assert!(cpu.flag_c()); // C remains true!

        let res = cpu.alu_dec(0x01);
        assert_eq!(res, 0x00);
        assert!(cpu.flag_z());
        assert!(cpu.flag_n());
        assert!(!cpu.flag_h());
        assert!(cpu.flag_c()); // C remains true!
    }

    fn make_test_bus() -> Bus {
        use crate::cartridge::Cartridge;
        let mut rom = vec![0; 0x8000];
        let mut chk = 0u8;
        for i in 0x0134..=0x014C {
            chk = chk.wrapping_sub(rom[i]).wrapping_sub(1);
        }
        rom[0x014D] = chk;
        let cart = Cartridge::new(rom).unwrap();
        Bus::new(cart)
    }

    #[test]
    fn test_add_hl() {
        let mut cpu = Cpu::new();
        cpu.set_flag_z(true); // Z flag should be preserved
        cpu.set_hl(0x0FFF);
        cpu.add_hl(0x0001);

        assert_eq!(cpu.hl(), 0x1000);
        assert!(cpu.flag_z()); // Preserved
        assert!(!cpu.flag_n());
        assert!(cpu.flag_h()); // Half-carry from bit 11 to 12
        assert!(!cpu.flag_c());

        // Test carry overflow
        cpu.set_hl(0xFFFF);
        cpu.add_hl(0x0001);
        assert_eq!(cpu.hl(), 0x0000);
        assert!(cpu.flag_c());
    }

    #[test]
    fn test_daa_addition_and_subtraction() {
        let mut cpu = Cpu::new();

        // 45 + 38 = 83 in BCD
        cpu.a = 0x45;
        cpu.alu_add(0x38); // 0x45 + 0x38 = 0x7D (binary)
        cpu.daa();
        assert_eq!(cpu.a, 0x83);
        assert!(!cpu.flag_c());
        assert!(!cpu.flag_z());

        // 83 - 38 = 45 in BCD
        cpu.a = 0x83;
        cpu.alu_sub(0x38); // 0x83 - 0x38 = 0x4B (binary)
        cpu.daa();
        assert_eq!(cpu.a, 0x45);
        assert!(!cpu.flag_c());
        assert!(!cpu.flag_z());
    }

    #[test]
    fn test_execute_cb() {
        let mut bus = make_test_bus();
        let mut cpu = Cpu::new();

        // Test SWAP A (0xCB 0x37)
        bus.write_byte(0xC000, 0xCB);
        bus.write_byte(0xC001, 0x37);
        cpu.pc = 0xC000;
        cpu.a = 0x3A;
        let cycles = cpu.step(&mut bus);
        assert_eq!(cycles, 8);
        assert_eq!(cpu.a, 0xA3);

        // Test BIT 3, B (0xCB 0x58)
        bus.write_byte(0xC002, 0xCB);
        bus.write_byte(0xC003, 0x58);
        cpu.pc = 0xC002;
        cpu.b = 0x08; // bit 3 is 1
        let cycles = cpu.step(&mut bus);
        assert_eq!(cycles, 8);
        assert!(!cpu.flag_z()); // bit is 1, so Z is false
        assert!(cpu.flag_h());

        // Test SET 7, C (0xCB 0xF9)
        bus.write_byte(0xC004, 0xCB);
        bus.write_byte(0xC005, 0xF9);
        cpu.pc = 0xC004;
        cpu.c = 0x00;
        let cycles = cpu.step(&mut bus);
        assert_eq!(cycles, 8);
        assert_eq!(cpu.c, 0x80);

        // Test RES 7, C (0xCB 0xB9)
        bus.write_byte(0xC006, 0xCB);
        bus.write_byte(0xC007, 0xB9);
        cpu.pc = 0xC006;
        cpu.c = 0x80;
        let cycles = cpu.step(&mut bus);
        assert_eq!(cycles, 8);
        assert_eq!(cpu.c, 0x00);
    }

    #[test]
    fn test_step_loads_and_stack() {
        let mut bus = make_test_bus();
        let mut cpu = Cpu::new();

        // 1. LD BC, 0x1234 (0x01, 0x34, 0x12)
        bus.write_byte(0xC000, 0x01);
        bus.write_byte(0xC001, 0x34);
        bus.write_byte(0xC002, 0x12);

        // 2. PUSH BC (0xC5)
        bus.write_byte(0xC003, 0xC5);

        // 3. POP DE (0xD1)
        bus.write_byte(0xC004, 0xD1);

        cpu.pc = 0xC000;
        cpu.sp = 0xFFFE;

        let c1 = cpu.step(&mut bus);
        assert_eq!(c1, 12);
        assert_eq!(cpu.bc(), 0x1234);

        let c2 = cpu.step(&mut bus);
        assert_eq!(c2, 16);
        assert_eq!(cpu.sp, 0xFFFC);

        let c3 = cpu.step(&mut bus);
        assert_eq!(c3, 12);
        assert_eq!(cpu.de(), 0x1234);
        assert_eq!(cpu.sp, 0xFFFE);
    }

    #[test]
    fn test_interrupt_service() {
        let mut bus = make_test_bus();
        let mut cpu = Cpu::new();

        cpu.pc = 0x0100;
        cpu.ime = true;
        bus.ie = 0x01; // Enable VBlank interrupt
        bus.if_flag = 0x01; // Request VBlank interrupt

        let cycles = cpu.step(&mut bus);
        assert_eq!(cycles, 20); // 5 M-cycles (20 T-cycles)
        assert_eq!(cpu.pc, 0x0040); // Jumped to VBlank vector
        assert!(!cpu.ime); // IME reset to false
        assert_eq!(bus.if_flag & 0x01, 0); // VBlank flag cleared in IF
        assert_eq!(cpu.sp, 0xFFFC); // Old PC (0x0100) pushed to stack
    }

    #[test]
    fn test_halt_bug() {
        let mut bus = make_test_bus();
        let mut cpu = Cpu::new();

        cpu.ime = false; // IME is disabled
        bus.ie = 0x01;   // VBlank enabled in IE
        bus.if_flag = 0x01; // VBlank pending in IF

        // Write HALT (0x76) followed by NOP (0x00)
        bus.write_byte(0xC000, 0x76);
        bus.write_byte(0xC001, 0x00);
        cpu.pc = 0xC000;

        cpu.step(&mut bus); // Executes HALT with pending interrupt and IME=false
        assert!(cpu.halt_bug);
        assert!(!cpu.halted); // Does NOT enter halt state
        assert_eq!(cpu.pc, 0xC001);

        // Next fetch should trigger the bug: read byte at 0xC001 without incrementing PC
        let byte = cpu.fetch_byte(&bus);
        assert_eq!(byte, 0x00);
        assert_eq!(cpu.pc, 0xC001); // PC was NOT incremented!
        assert!(!cpu.halt_bug);

        // Next fetch should increment PC normally
        let byte2 = cpu.fetch_byte(&bus);
        assert_eq!(byte2, 0x00);
        assert_eq!(cpu.pc, 0xC002);
    }

    #[test]
    fn test_ei_delay() {
        let mut bus = make_test_bus();
        let mut cpu = Cpu::new();

        cpu.ime = false;
        // 0xC000: EI (0xFB)
        // 0xC001: NOP (0x00)
        // 0xC002: NOP (0x00)
        bus.write_byte(0xC000, 0xFB);
        bus.write_byte(0xC001, 0x00);
        bus.write_byte(0xC002, 0x00);
        cpu.pc = 0xC000;

        // Step 1: EI executed -> ime should still be false
        cpu.step(&mut bus);
        assert!(!cpu.ime);
        assert_eq!(cpu.ime_scheduled, 1);

        // Step 2: NOP executed -> at the end of this instruction, ime becomes true
        cpu.step(&mut bus);
        assert!(cpu.ime);
        assert_eq!(cpu.ime_scheduled, 0);
    }

    #[test]
    fn test_conditional_branch_timing() {
        let mut bus = make_test_bus();
        let mut cpu = Cpu::new();

        // 0xC000: JR NZ, +2 (0x20, 0x02)
        bus.write_byte(0xC000, 0x20);
        bus.write_byte(0xC001, 0x02);

        // Condition TAKEN (Z = false)
        cpu.pc = 0xC000;
        cpu.set_flag_z(false);
        let cycles_taken = cpu.step(&mut bus);
        assert_eq!(cycles_taken, 12);
        assert_eq!(cpu.pc, 0xC004); // 0xC002 + 2

        // Condition NOT TAKEN (Z = true)
        cpu.pc = 0xC000;
        cpu.set_flag_z(true);
        let cycles_not_taken = cpu.step(&mut bus);
        assert_eq!(cycles_not_taken, 8);
        assert_eq!(cpu.pc, 0xC002); // 0xC000 + 2 (just fetched opcode + offset)
    }

    #[test]
    fn test_add_sp_e_flags() {
        let mut bus = make_test_bus();
        let mut cpu = Cpu::new();

        // 0xC000: ADD SP, 1 (0xE8, 0x01)
        bus.write_byte(0xC000, 0xE8);
        bus.write_byte(0xC001, 0x01);

        cpu.pc = 0xC000;
        cpu.sp = 0x000F;
        cpu.step(&mut bus);

        assert_eq!(cpu.sp, 0x0010);
        assert!(!cpu.flag_z()); // Always 0
        assert!(!cpu.flag_n()); // Always 0
        assert!(cpu.flag_h());  // 0x0F + 0x01 > 0x0F
        assert!(!cpu.flag_c()); // 0x0F + 0x01 <= 0xFF
    }
}
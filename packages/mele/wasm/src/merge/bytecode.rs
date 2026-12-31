//! Which bytes of a compiled script name something or point at an object.

use super::package::{Game, Reader};
use super::props::{Field, Walker, What};

const END_OF_PARAMETERS: u8 = 0x16;

/// Walks a whole script.
pub fn walk(w: &mut Walker<'_>, r: &mut Reader<'_>, end: usize) -> Result<(), String> {
    while r.at < end {
        expression(w, r, 0)?;
    }
    if r.at == end {
        Ok(())
    } else {
        Err("its script is damaged: unexpected end".into())
    }
}

/// Walks what a call passes, up to the mark that ends it.
fn parameters(w: &mut Walker<'_>, r: &mut Reader<'_>, deep: u32) -> Result<(), String> {
    while expression(w, r, deep)? != END_OF_PARAMETERS {}
    Ok(())
}

/// Walks one expression, and says which it is.
fn expression(w: &mut Walker<'_>, r: &mut Reader<'_>, deep: u32) -> Result<u8, String> {
    if deep > 200 {
        return Err("its script has too many nested levels".into());
    }
    let deep = deep + 1;
    let at = r.at;
    let code = r.u8()?;
    let third = w.package.game == Game::Le3;
    match code {
        // Variables, constants of objects, and what a call returns.
        0x00..=0x02 | 0x0E | 0x20 | 0x29 | 0x3A | 0x48 => drop(w.object(r)?),
        0x5B..=0x5F => drop(w.object(r)?),
        0x60..=0x62 if third => drop(w.object(r)?),
        // What stands alone.
        0x08
        | 0x0B
        | 0x15
        | 0x16
        | 0x17
        | 0x25..=0x28
        | 0x2A
        | 0x30
        | 0x31
        | 0x3F
        | 0x4A
        | 0x53 => {}
        0x04 | 0x0D | 0x2D | 0x36 | 0x51 => drop(expression(w, r, deep)?),
        0x05 => {
            w.object(r)?;
            r.u8()?;
            expression(w, r, deep)?;
        }
        0x06 | 0x5A => drop(r.u16()?),
        0x07 | 0x18 => {
            r.u16()?;
            expression(w, r, deep)?;
        }
        0x09 => {
            r.take(3)?;
            expression(w, r, deep)?;
        }
        0x0A => {
            if r.u16()? != 0xFFFF {
                expression(w, r, deep)?;
            }
        }
        // Labels, up to one with no name.
        0x0C => {
            while &*w.name(r)?.text != "None" {
                r.i32()?;
            }
            r.i32()?;
        }
        0x0F | 0x10 | 0x14 | 0x1A | 0x44 => {
            expression(w, r, deep)?;
            expression(w, r, deep)?;
        }
        0x11 => {
            for _ in 0..5 {
                expression(w, r, deep)?;
            }
        }
        0x12 | 0x19 => {
            expression(w, r, deep)?;
            r.u16()?;
            w.object(r)?;
            r.u8()?;
            expression(w, r, deep)?;
        }
        0x13 | 0x2E | 0x52 => {
            w.object(r)?;
            expression(w, r, deep)?;
        }
        0x1B | 0x37 => {
            w.name(r)?;
            parameters(w, r, deep)?;
        }
        0x1C => {
            w.object(r)?;
            parameters(w, r, deep)?;
        }
        0x1D | 0x1E | 0x4F => drop(r.take(4)?),
        0x1F => while r.u8()? != 0 {},
        0x21 | 0x4B => drop(w.name(r)?),
        0x22 | 0x23 => drop(r.take(12)?),
        0x24 | 0x2C => drop(r.u8()?),
        0x2F => {
            expression(w, r, deep)?;
            r.u16()?;
        }
        0x32 | 0x33 => {
            w.object(r)?;
            expression(w, r, deep)?;
            expression(w, r, deep)?;
        }
        0x35 => {
            w.object(r)?;
            w.object(r)?;
            r.take(2)?;
            expression(w, r, deep)?;
        }
        0x38 | 0x50 => {
            r.u8()?;
            expression(w, r, deep)?;
        }
        0x39 | 0x3B..=0x3E | 0x40 | 0x54 => parameters(w, r, deep)?,
        0x42 => {
            r.u8()?;
            w.object(r)?;
            w.name(r)?;
            parameters(w, r, deep)?;
        }
        0x43 => {
            w.name(r)?;
            w.object(r)?;
        }
        0x45 => {
            expression(w, r, deep)?;
            r.u16()?;
            expression(w, r, deep)?;
            r.u16()?;
            expression(w, r, deep)?;
        }
        0x46 | 0x47 | 0x55 | 0x56 | 0x57 | 0x59 => {
            expression(w, r, deep)?;
            r.u16()?;
            parameters(w, r, deep)?;
        }
        0x49 => {
            r.u16()?;
            expression(w, r, deep)?;
            expression(w, r, deep)?;
        }
        0x58 => {
            expression(w, r, deep)?;
            expression(w, r, deep)?;
            r.u8()?;
            expression(w, r, deep)?;
            r.u16()?;
        }
        0x63 | 0x64 if third => {
            w.object(r)?;
            r.take(3)?;
        }
        0x65 if third => {
            w.name(r)?;
            w.fields.push(Field {
                at: r.at,
                what: What::Place,
            });
            r.u16()?;
            parameters(w, r, deep)?;
        }
        // Functions of the engine, by number: some take a second byte.
        0x70.. => {
            if third && code < 0x80 {
                r.u8()?;
            }
            parameters(w, r, deep)?;
        }
        0x60..=0x6F if !third => {
            r.u8()?;
            parameters(w, r, deep)?;
        }
        _ => return Err(format!("its script has an unknown code, {code:#x} at {at}")),
    }
    Ok(code)
}

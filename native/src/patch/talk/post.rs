//! Carries messages between the games inside those of the engine's voice chat:
//! from everybody to the host, and from the host to everybody.

use super::super::player::{self, HOST};
use super::super::{Edit, engine_base};
use super::message::{self, MOST};
use crate::Ptr;
use crate::command::method;
use std::sync::atomic::{AtomicUsize, Ordering};

// engine.dll 6905.
const CLIENT_STATE: usize = 0x0009_6020;
const CHANNEL: usize = 0x10;
const SIGN_ON: usize = 0x68;
const OWN_SLOT: usize = 0xD8;
const PLACES: usize = 0x110;
const IN_GAME: i32 = 6;
const READ_BITS: usize = 0x0026_8860;
// CLC_VoiceData, SVC_VoiceData, and what is where in them.
const TO_HOST: usize = 0x0032_BBE4;
const TO_CLIENT: usize = 0x0032_CD70;
const TO_HOST_BITS: usize = 0x10;
const TO_HOST_READER: usize = 0x14;
const FROM: usize = 0x10;
const TO_CLIENT_BITS: usize = 0x18;
const TO_CLIENT_READER: usize = 0x2C;
// INetChannel, and its buffer for voices: how many bits fit, and how many there
// are.
const SEND: usize = 0xA4 / 4;
const FITS: usize = 0x70;
const HAS: usize = 0x74;
// More than what the engine writes around the data.
const AROUND: i32 = 512;
// How many bytes it takes in a second. The engine allows no more than 30000,
// which is too few for a level with four players and their voices.
const SPEED: usize = 0xB0;
const FAST: i32 = 200_000;
// The server's clients, and IClient inside each.
const CLIENTS: usize = 0x0063_FC6C;
const COUNT: usize = 0x0063_FC78;
const ICLIENT: usize = 4;
const SLOT_OF: usize = 0x38 / 4;
const CHANNEL_OF: usize = 0x48 / 4;
const TELL: usize = 0x74 / 4;
const IS_ACTIVE: usize = 0x84 / 4;
const IS_FAKE: usize = 0x9C / 4;

static FROM_CLIENT: AtomicUsize = AtomicUsize::new(0);
static FROM_HOST: AtomicUsize = AtomicUsize::new(0);

// ProcessVoiceData of CGameClient and of CClientState.
pub(in crate::patch) const EDITS: &[Edit] = &[
    Edit::hook(
        0x0034_E094,
        0x0011_A950,
        || from_client as *const () as usize,
        &FROM_CLIENT,
    ),
    Edit::hook(
        0x0033_FFBC,
        0x001C_DD30,
        || from_host as *const () as usize,
        &FROM_HOST,
    ),
];

type Process = unsafe extern "thiscall" fn(Ptr, Ptr) -> bool;
type Send = unsafe extern "thiscall" fn(Ptr, *const u32, bool, bool) -> bool;
type Number = unsafe extern "thiscall" fn(Ptr) -> i32;
type Test = unsafe extern "thiscall" fn(Ptr) -> bool;
type Channel = unsafe extern "thiscall" fn(Ptr) -> Ptr;

/// This computer's place in the game it is in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Seat {
    pub slot: usize,
    pub places: i32,
}

unsafe fn client_state() -> Option<Ptr> {
    type State = unsafe extern "C" fn() -> Ptr;
    let state: State = unsafe { std::mem::transmute(engine_base()? + CLIENT_STATE) };
    let state = unsafe { state() };
    (!state.is_null()).then_some(state)
}

// None until the player is all the way in.
pub(super) unsafe fn seat() -> Option<Seat> {
    unsafe {
        let state = client_state()?;
        let get = |offset: usize| *state.byte_add(offset).cast::<i32>();
        let slot = usize::try_from(get(OWN_SLOT)).ok()? + 1;
        (get(SIGN_ON) == IN_GAME && player::slots().contains(&slot)).then(|| Seat {
            slot,
            places: get(PLACES),
        })
    }
}

// How many can play in the game that this computer is in, or about to be in.
pub(super) unsafe fn places() -> i32 {
    unsafe { client_state().map_or(0, |state| *state.byte_add(PLACES).cast()) }
}

// Whether the game that this computer is in runs on it as well.
pub(super) unsafe fn is_host() -> bool {
    unsafe { player::connected(HOST) }.is_some()
}

// The engine takes the data in whole words.
fn words(data: &[u8]) -> Vec<u32> {
    let word = |part: &[u8]| {
        let mut word = [0; 4];
        word[..part.len()].copy_from_slice(part);
        u32::from_le_bytes(word)
    };
    data.chunks(4).map(word).collect()
}

fn address(words: &[u32]) -> u32 {
    words.as_ptr() as usize as u32
}

// Whatever does not fit breaks off in the middle, and whoever gets that loses
// the connection. That happens while nothing can be sent for a moment, as to
// somebody who has only just come in.
unsafe fn room(channel: Ptr, data: &[u8]) -> bool {
    let get = |offset: usize| unsafe { *channel.byte_add(offset).cast::<i32>() };
    !channel.is_null() && fits(get(FITS), get(HAS), data.len())
}

fn fits(fits: i32, has: i32, bytes: usize) -> bool {
    has >= 0 && fits.saturating_sub(has) >= bytes as i32 * 8 + AROUND
}

pub(super) unsafe fn to_host(data: &[u8]) {
    if data.len() > MOST {
        return;
    }
    unsafe {
        let (Some(base), Some(state)) = (engine_base(), client_state()) else {
            return;
        };
        let channel = *state.byte_add(CHANNEL).cast::<Ptr>();
        if *state.byte_add(SIGN_ON).cast::<i32>() != IN_GAME || !room(channel, data) {
            return;
        }
        let data_words = words(data);
        let bits = data.len() as u32 * 8;
        let mut message = [0u32; 0x58 / 4];
        message[0] = (base + TO_HOST) as u32;
        message[TO_HOST_BITS / 4] = bits;
        message[0x1C / 4] = u32::MAX;
        // Its bf_write: where, how many bytes and bits fit, and how many there are.
        message[0x38 / 4] = address(&data_words);
        message[0x3C / 4] = data_words.len() as u32 * 4;
        message[0x40 / 4] = data_words.len() as u32 * 32;
        message[0x44 / 4] = bits;
        let send: Send = std::mem::transmute(method(channel, SEND));
        send(channel, message.as_ptr(), false, true);
    }
}

// To every guest who is all the way in, except for one.
pub(super) unsafe fn to_guests(from: usize, except: usize, data: &[u8]) {
    let Some(base) = engine_base().filter(|_| data.len() <= MOST) else {
        return;
    };
    unsafe {
        let list = *((base + CLIENTS) as *const *const Ptr);
        let count = *((base + COUNT) as *const i32);
        if list.is_null() {
            return;
        }
        let data_words = words(data);
        let mut message = [0u32; 0x68 / 4];
        message[0] = (base + TO_CLIENT) as u32;
        message[FROM / 4] = from.saturating_sub(HOST) as u32;
        message[TO_CLIENT_BITS / 4] = data.len() as u32 * 8;
        message[0x28 / 4] = 0x0101;
        message[0x34 / 4] = u32::MAX;
        message[0x50 / 4] = address(&data_words);
        for i in 0..usize::try_from(count).unwrap_or(0) {
            let entry = *list.add(i);
            if entry.is_null() {
                continue;
            }
            let client = entry.byte_add(ICLIENT);
            let active: Test = std::mem::transmute(method(client, IS_ACTIVE));
            let fake: Test = std::mem::transmute(method(client, IS_FAKE));
            let slot = slot_of(client);
            if slot == HOST || slot == except || !active(client) || fake(client) {
                continue;
            }
            let channel: Channel = std::mem::transmute(method(client, CHANNEL_OF));
            let channel = channel(client);
            if channel.is_null() {
                continue;
            }
            let speed = channel.byte_add(SPEED).cast::<i32>();
            *speed = (*speed).max(FAST);
            if !room(channel, data) {
                continue;
            }
            let send: Send = std::mem::transmute(method(client, TELL));
            send(client, message.as_ptr(), false, true);
        }
    }
}

unsafe fn slot_of(client: Ptr) -> usize {
    unsafe {
        let get: Number = std::mem::transmute(method(client, SLOT_OF));
        usize::try_from(get(client)).map_or(0, |slot| slot + 1)
    }
}

// The data of a message, whose own reader stays where it is.
unsafe fn read(message: Ptr, bits: usize, reader: usize) -> Vec<u8> {
    type Read = unsafe extern "thiscall" fn(*mut [u32; 9], *mut u32, i32);
    let Some(base) = engine_base() else {
        return Vec::new();
    };
    unsafe {
        let bits = (*message.byte_add(bits).cast::<i32>()).clamp(0, MOST as i32 * 8);
        let mut reader = *message.byte_add(reader).cast::<[u32; 9]>();
        let mut data = vec![0u32; (bits as usize).div_ceil(32)];
        let read: Read = std::mem::transmute(base + READ_BITS);
        read(&raw mut reader, data.as_mut_ptr(), bits);
        let mut bytes: Vec<u8> = data.iter().flat_map(|word| word.to_le_bytes()).collect();
        bytes.truncate(bits as usize / 8);
        bytes
    }
}

unsafe extern "thiscall" fn from_client(this: Ptr, message: Ptr) -> bool {
    unsafe {
        let data = read(message, TO_HOST_BITS, TO_HOST_READER);
        if !message::is_ours(&data) {
            let original: Process = std::mem::transmute(FROM_CLIENT.load(Ordering::Acquire));
            return original(this, message);
        }
        super::told(slot_of(this.byte_sub(4)), &data);
        true
    }
}

unsafe extern "thiscall" fn from_host(this: Ptr, message: Ptr) -> bool {
    unsafe {
        let data = read(message, TO_CLIENT_BITS, TO_CLIENT_READER);
        if !message::is_ours(&data) {
            let original: Process = std::mem::transmute(FROM_HOST.load(Ordering::Acquire));
            return original(this, message);
        }
        let from = *message.byte_add(FROM).cast::<i32>();
        super::heard(usize::try_from(from).map_or(0, |slot| slot + 1), &data);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_is_laid_out_in_words() {
        assert_eq!(words(&[1, 2, 3, 4, 5]), [0x0403_0201, 5]);
        assert!(words(&[]).is_empty());
    }

    #[test]
    fn nothing_is_sent_that_would_break_off() {
        assert!(fits(32_000, 0, 119));
        assert!(fits(32_000, 32_000 - 119 * 8 - AROUND, 119));
        assert!(!fits(32_000, 32_001 - 119 * 8 - AROUND, 119));
        assert!(!fits(32_000, 32_000, 1));
        // There is no buffer at all.
        assert!(!fits(0, 0, 1));
        assert!(!fits(32_000, -1, 1));
    }
}

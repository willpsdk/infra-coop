//! Gives everyone their own place back. A checkpoint starts the server again and
//! the guests come in as fast as their computers load. The engine hands out its
//! places in that order, so they would take over each other's players.

use crate::patch::{Edit, network, player::PLAYERS};
use crate::{Ptr, console::log, session::is_coop};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

// engine.dll 6905: CBaseServer::GetFreeClient, and its call in ConnectClient.
const FREE_CLIENT: usize = 0x0013_6E50;
const CALL: usize = 0x0013_7C73;
// CBaseServer's limit, and its list of clients.
const LIMIT: usize = 0x104;
const CLIENTS: usize = 0x114;
const COUNT: usize = 0x120;
// CBaseClient
const SIGNON: usize = 0xE0;
const FAKE: usize = 0x308;
const CONNECTED: i32 = 2;

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

type FreeClient = unsafe extern "thiscall" fn(Ptr, Ptr) -> Ptr;

pub(in crate::patch) const EDITS: &[Edit] = &[Edit::call(
    CALL,
    FREE_CLIENT,
    || free_client as *const () as usize,
    &ORIGINAL,
)];

// Who last had each place after the host's.
type Places = [Option<u64>; PLAYERS];
static PLACES: Mutex<Places> = Mutex::new([None; PLAYERS]);

// The place for someone who comes in: their own, else one nobody has had, else any.
fn choose(places: &Places, who: u64, free: impl Fn(usize) -> bool) -> Option<usize> {
    let open = || (1..PLAYERS).filter(|&place| free(place));
    open()
        .find(|&place| places[place] == Some(who))
        .or_else(|| open().find(|&place| places[place].is_none()))
        .or_else(|| open().next())
}

fn remember(places: &mut Places, who: u64, place: usize) {
    for known in places.iter_mut().filter(|known| **known == Some(who)) {
        *known = None;
    }
    places[place] = Some(who);
}

unsafe fn clients(server: Ptr) -> Vec<Ptr> {
    let count = unsafe { *server.byte_add(COUNT).cast::<i32>() };
    let list = unsafe { *server.byte_add(CLIENTS).cast::<*const Ptr>() };
    match usize::try_from(count) {
        Ok(count) if !list.is_null() => unsafe { std::slice::from_raw_parts(list, count) }.into(),
        _ => Vec::new(),
    }
}

unsafe fn fake(client: Ptr) -> *mut bool {
    unsafe { client.byte_add(FAKE).cast() }
}

unsafe fn is_free(client: Ptr) -> bool {
    unsafe { *client.byte_add(SIGNON).cast::<i32>() < CONNECTED && !*fake(client) }
}

unsafe extern "thiscall" fn free_client(server: Ptr, address: Ptr) -> Ptr {
    let original: FreeClient = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    let limit = unsafe { *server.byte_add(LIMIT).cast::<i32>() };
    let who = unsafe { network::identity(address) };
    let (Some(who), true) = (who, is_coop(limit)) else {
        return unsafe { original(server, address) };
    };
    // Whoever is still connected takes their old place in there.
    let first = unsafe { original(server, address) };
    let mut now = unsafe { clients(server) };
    let Some(given) = now.iter().position(|&client| client == first) else {
        return first;
    };
    let Ok(mut places) = PLACES.lock() else {
        return first;
    };
    let limit = limit as usize;
    let free = |place: usize| {
        place < limit
            && now
                .get(place)
                .is_none_or(|&client| unsafe { is_free(client) })
    };
    let wanted = match choose(&places, who, free) {
        Some(place) if given != 0 => place,
        _ => given,
    };
    // Places are made one after the other, by whoever finds the others taken.
    while now.len() <= wanted {
        let open: Vec<Ptr> = now
            .iter()
            .copied()
            .filter(|&client| unsafe { is_free(client) })
            .collect();
        for &client in &open {
            unsafe { *fake(client) = true };
        }
        let made = unsafe { original(server, address) };
        for &client in &open {
            unsafe { *fake(client) = false };
        }
        let after = unsafe { clients(server) };
        if made.is_null() || after.len() <= now.len() {
            return first;
        }
        now = after;
    }
    if wanted != 0 {
        remember(&mut places, who, wanted);
        log(&format!("join: slot {}", wanted + 1));
    }
    now[wanted]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everyone_gets_their_own_place_back() {
        let mut places = [None; PLAYERS];
        for who in [7, 8, 9] {
            let place = choose(&places, who, |place| places[place].is_none()).unwrap();
            remember(&mut places, who, place);
        }
        assert_eq!(places, [None, Some(7), Some(8), Some(9)]);
        assert_eq!(choose(&places, 9, |_| true), Some(3));
        assert_eq!(choose(&places, 7, |place| place != 3), Some(1));
        // Someone new takes a place that is left, and it is theirs from then on.
        assert_eq!(choose(&places, 5, |place| place == 2), Some(2));
        remember(&mut places, 5, 2);
        assert_eq!(places, [None, Some(7), Some(5), Some(9)]);
        assert_eq!(choose(&places, 8, |_| false), None);
    }
}

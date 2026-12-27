//! Seats for the guests. In the meeting at the start, and in the helicopter at
//! the end, the player sits in a vehicle with a single place. The others get one
//! each for as long as the host sits.

use super::player::{self, HOST, PLAYERS, Vector};
use super::{cameras, held, reading, story, team};
use crate::{Ptr, command::method, console::log};
use std::ffi::{CStr, CString};
use std::sync::atomic::{AtomicU32, Ordering};

// server.dll 6905.
const HAMMER_ID: usize = 0x204;
// CBasePlayer::m_hVehicle and LeaveVehicle
const VEHICLE: usize = 0xBC8;
const LEAVE: usize = 0x6A4 / 4;
const GUESTS: usize = PLAYERS - HOST;
// One name for each guest.
const NAMES: [&CStr; GUESTS] = [c"infra_mp_seat", c"infra_mp_seat_3", c"infra_mp_seat_4"];
const NONE: u32 = u32::MAX;

struct Place {
    map: &'static str,
    id: i32,
    script: &'static CStr,
    // From the host's seat. Without a chair of its own if it is the same place.
    beside: [Vector; GUESTS],
}

const PLACES: &[Place] = &[
    Place {
        map: "infra_c1_m1_office",
        id: 5_019_251,
        script: c"scripts/vehicles/infra_player_intro.txt",
        // Two beside the host and one behind, clear of the desks.
        beside: [[-38.0, 4.0, 0.0], [40.0, 4.0, 0.0], [0.0, 42.0, 0.0]],
    },
    Place {
        map: "infra_c10_m3",
        id: 482_228,
        script: c"scripts/vehicles/infra_player_roof_helicopter.txt",
        beside: [[0.0; 3]; GUESTS],
    },
    Place {
        map: "infra_ee_city_gates",
        id: 183_040,
        script: c"scripts/vehicles/infra_player_intro.txt",
        beside: [[0.0; 3]; GUESTS],
    },
    Place {
        map: "infra_ee_city_gates",
        id: 186_270,
        script: c"scripts/vehicles/infra_player_intro.txt",
        beside: [[0.0; 3]; GUESTS],
    },
];

// The seat of the host that each guest was already helped to one beside.
static DONE: [AtomicU32; GUESTS] = [const { AtomicU32::new(NONE) }; GUESTS];

pub(super) fn begin() {
    for done in &DONE {
        done.store(NONE, Ordering::Release);
    }
}

fn place(map: &[u8], id: i32) -> Option<&'static Place> {
    PLACES.iter().find(|place| {
        place.id == id
            && map
                .get(..place.map.len())
                .is_some_and(|map| map.eq_ignore_ascii_case(place.map.as_bytes()))
    })
}

unsafe fn vehicle_of(player: Ptr) -> Option<Ptr> {
    unsafe { player::from_handle(*player.byte_add(VEHICLE).cast::<u32>()) }
}

fn text(v: Vector) -> CString {
    CString::new(format!("{} {} {}", v[0], v[1], v[2])).unwrap_or_default()
}

unsafe fn seat(base: usize, theirs: Ptr, place: &Place, who: usize, guest: Ptr) {
    let (beside, name) = (place.beside[who], NAMES[who]);
    let at = unsafe { player::origin(theirs) };
    let angles = unsafe { player::angles(theirs) };
    let own_chair = beside != [0.0; 3];
    // One that a saved game brought back, or a guest who left.
    for old in unsafe { held::entities(base) } {
        if unsafe { player::name(old) } == name {
            unsafe { held::remove(base, old) };
        }
    }
    let seat = unsafe {
        held::spawn(
            c"prop_vehicle_choreo_generic",
            &[
                (c"targetname", name),
                (c"model", player::model(theirs)),
                (c"vehiclescript", place.script),
                (c"origin", &text(std::array::from_fn(|i| at[i] + beside[i]))),
                (c"angles", &text(angles)),
                (c"rendermode", if own_chair { c"0" } else { c"10" }),
            ],
        )
    };
    let Some(seat) = seat else {
        return log("seat: there is none for a guest");
    };
    // The helicopter takes it along.
    if let Some(parent) = unsafe { player::parent(theirs) } {
        unsafe { held::set_parent(base, seat, parent) };
    }
    reading::acting_for(guest, || unsafe { story::sit(seat, guest) });
    if unsafe { vehicle_of(guest) } == Some(seat) {
        log("seat: a guest sits down as well");
    } else {
        log("seat: a guest could not sit down");
        unsafe { held::remove(base, seat) };
    }
}

unsafe fn stand_up(base: usize, seat: Ptr, guest: Ptr, host: Ptr) {
    type Leave = unsafe extern "thiscall" fn(Ptr, *const Vector, *const Vector);
    unsafe {
        let leave: Leave = std::mem::transmute(method(guest, LEAVE));
        let at = player::origin(host);
        leave(guest, &at, &player::angles(host));
        team::stand_beside(guest, host);
        held::remove(base, seat);
    }
    log("seat: a guest stands up as well");
}

pub(super) unsafe fn frame(host: Ptr, slot: usize, guest: Ptr) {
    let (Some(base), Some(who)) = (player::server(), slot.checked_sub(HOST + 1)) else {
        return;
    };
    let (done, name) = (&DONE[who], NAMES[who]);
    let (theirs, own) = unsafe { (vehicle_of(host), vehicle_of(guest)) };
    match (theirs, own) {
        (Some(theirs), None) => {
            let handle = unsafe { player::handle(theirs) };
            let id = unsafe { *theirs.byte_add(HAMMER_ID).cast::<i32>() };
            if done.load(Ordering::Acquire) != handle
                && let Some(place) = place(unsafe { player::map() }.to_bytes(), id)
                && unsafe { player::alive(guest) && cameras::own_eyes(guest) }
            {
                done.store(handle, Ordering::Release);
                unsafe { seat(base, theirs, place, who, guest) };
            }
        }
        (None, own) => {
            done.store(NONE, Ordering::Release);
            if let Some(own) = own
                && unsafe { player::name(own) } == name
            {
                unsafe { stand_up(base, own, guest, host) };
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_meeting_has_a_second_chair() {
        assert!(place(b"INFRA_c1_m1_office", 5_019_251).is_some());
        assert!(place(b"infra_c1_m2_office", 5_019_251).is_none());
        assert!(place(b"infra_c1_m1_office", 1).is_none());
    }
}

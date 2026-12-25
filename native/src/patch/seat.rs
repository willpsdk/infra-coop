//! A seat for the partner. In the meeting at the start, and in the helicopter at
//! the end, the player sits in a vehicle with a single place. The other gets one
//! of their own for as long as the host sits.

use super::player::{self, Vector};
use super::{cameras, held, reading, story, team};
use crate::{Ptr, command::method, console::log};
use std::ffi::{CStr, CString};
use std::sync::atomic::{AtomicU32, Ordering};

// server.dll 6905.
const HAMMER_ID: usize = 0x204;
// CBasePlayer::m_hVehicle and LeaveVehicle
const VEHICLE: usize = 0xBC8;
const LEAVE: usize = 0x6A4 / 4;
const NAME: &CStr = c"infra_mp_seat";
const NONE: u32 = u32::MAX;

struct Place {
    map: &'static str,
    id: i32,
    script: &'static CStr,
    // From the host's seat. Without a chair of its own if it is the same place.
    beside: Vector,
}

const PLACES: &[Place] = &[
    Place {
        map: "infra_c1_m1_office",
        id: 5_019_251,
        script: c"scripts/vehicles/infra_player_intro.txt",
        beside: [-38.0, 4.0, 0.0],
    },
    Place {
        map: "infra_c10_m3",
        id: 482_228,
        script: c"scripts/vehicles/infra_player_roof_helicopter.txt",
        beside: [0.0; 3],
    },
    Place {
        map: "infra_ee_city_gates",
        id: 183_040,
        script: c"scripts/vehicles/infra_player_intro.txt",
        beside: [0.0; 3],
    },
    Place {
        map: "infra_ee_city_gates",
        id: 186_270,
        script: c"scripts/vehicles/infra_player_intro.txt",
        beside: [0.0; 3],
    },
];

// The seat of the host that the guest was already helped to one beside.
static DONE: AtomicU32 = AtomicU32::new(NONE);

pub(super) fn begin() {
    DONE.store(NONE, Ordering::Release);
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

unsafe fn seat(base: usize, theirs: Ptr, place: &Place, guest: Ptr) {
    let at = unsafe { player::origin(theirs) };
    let angles = unsafe { player::angles(theirs) };
    let own_chair = place.beside != [0.0; 3];
    // One that a saved game brought back, or a guest who left.
    for old in unsafe { held::entities(base) } {
        if unsafe { player::name(old) } == NAME {
            unsafe { held::remove(base, old) };
        }
    }
    let seat = unsafe {
        held::spawn(
            c"prop_vehicle_choreo_generic",
            &[
                (c"targetname", NAME),
                (c"model", player::model(theirs)),
                (c"vehiclescript", place.script),
                (
                    c"origin",
                    &text(std::array::from_fn(|i| at[i] + place.beside[i])),
                ),
                (c"angles", &text(angles)),
                (c"rendermode", if own_chair { c"0" } else { c"10" }),
            ],
        )
    };
    let Some(seat) = seat else {
        return log("seat: there is none for the other player");
    };
    // The helicopter takes it along.
    if let Some(parent) = unsafe { player::parent(theirs) } {
        unsafe { held::set_parent(base, seat, parent) };
    }
    reading::acting_for(guest, || unsafe { story::sit(seat, guest) });
    if unsafe { vehicle_of(guest) } == Some(seat) {
        log("seat: the other player sits down as well");
    } else {
        log("seat: the other player could not sit down");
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
    log("seat: the other player stands up as well");
}

pub(super) unsafe fn frame(host: Ptr, guest: Ptr) {
    let Some(base) = player::server() else { return };
    let (theirs, own) = unsafe { (vehicle_of(host), vehicle_of(guest)) };
    match (theirs, own) {
        (Some(theirs), None) => {
            let handle = unsafe { player::handle(theirs) };
            let id = unsafe { *theirs.byte_add(HAMMER_ID).cast::<i32>() };
            if DONE.load(Ordering::Acquire) != handle
                && let Some(place) = place(unsafe { player::map() }.to_bytes(), id)
                && unsafe { player::alive(guest) && cameras::own_eyes(guest) }
            {
                DONE.store(handle, Ordering::Release);
                unsafe { seat(base, theirs, place, guest) };
            }
        }
        (None, own) => {
            DONE.store(NONE, Ordering::Release);
            if let Some(own) = own
                && unsafe { player::name(own) } == NAME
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

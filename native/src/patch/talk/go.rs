use super::super::player::{self, PLAYERS};
use super::super::{badge, cameras, client_base, entities, ride, team};
use super::message::Message;
use super::post;
use crate::{Ptr, checkpoint, console::log, session};

type Named = (usize, String);

fn find(everyone: &[Named], wanted: &str) -> Result<Named, String> {
    let wanted = wanted.trim().to_lowercase();
    let list = |some: &[&Named]| {
        let names: Vec<&str> = some.iter().map(|(_, name)| name.as_str()).collect();
        names.join(", ")
    };
    let all: Vec<&Named> = everyone.iter().collect();
    if all.is_empty() {
        return Err("tp: nobody else is in the game".into());
    }
    if wanted.is_empty() {
        return match all[..] {
            [only] => Ok(only.clone()),
            _ => Err(format!("tp <part of a name>: {}", list(&all))),
        };
    }
    let rules: [fn(&str, &str) -> bool; 3] = [
        |name, wanted| name == wanted,
        |name, wanted| name.starts_with(wanted),
        |name, wanted| name.contains(wanted),
    ];
    for rule in rules {
        let fits: Vec<&Named> = all
            .iter()
            .copied()
            .filter(|(_, name)| rule(&name.to_lowercase(), &wanted))
            .collect();
        match fits[..] {
            [] => {}
            [only] => return Ok(only.clone()),
            _ => return Err(format!("tp: that could be {}", list(&fits))),
        }
    }
    Err(format!("tp: nobody is called that, only {}", list(&all)))
}

unsafe fn others(me: usize) -> Vec<Named> {
    let Some(base) = client_base() else {
        return Vec::new();
    };
    (1..=PLAYERS)
        .filter(|&slot| slot != me && unsafe { entities::in_slot(base, slot) }.is_some())
        .map(|slot| (slot, badge::name(slot)))
        .collect()
}

pub(crate) extern "C" fn command(args: Ptr) {
    unsafe { ask(args, "tp", Message::Go) };
}

pub(crate) extern "C" fn summon(args: Ptr) {
    unsafe { ask(args, "summon", Message::Fetch) };
}

unsafe fn ask(args: Ptr, word: &str, message: fn(u8) -> Message) {
    let words: Vec<String> = (1..)
        .map_while(|i| unsafe { checkpoint::argument(args, i) })
        .collect();
    let Some(seat) = unsafe { post::seat() }.filter(|seat| session::is_coop(seat.places)) else {
        return log(&format!("{word}: only works in a co-op game"));
    };
    match find(&unsafe { others(seat.slot) }, &words.join(" ")) {
        Ok((slot, name)) => {
            log(&format!(
                "{word}: {name} (not while one of you is dead, driving, climbing or in a scene)"
            ));
            unsafe { post::to_host(&message(slot as u8).pack()) };
        }
        Err(why) => log(&why.replacen("tp", word, 1)),
    }
}

unsafe fn free(slot: usize) -> Option<Ptr> {
    unsafe { player::connected(slot) }.filter(|&player| unsafe {
        player::alive(player)
            && !player::is_held(slot)
            && !ride::aboard(slot)
            && !cameras::in_vehicle(player)
            && cameras::own_eyes(player)
    })
}

pub(super) unsafe fn bring(slot: usize, to: usize) {
    if slot == to || !player::slots().contains(&to) || !session::coop_active() {
        return;
    }
    let (Some(player), Some(other)) = (unsafe { free(slot) }, unsafe { free(to) }) else {
        return log("move: not now, one of them is not on foot");
    };
    log(if unsafe { team::join(player, other) } {
        "move: done"
    } else {
        "move: no room there"
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(names: &[&str]) -> Vec<Named> {
        (2..).zip(names.iter().map(|name| (*name).into())).collect()
    }

    #[test]
    fn a_part_of_a_name_is_enough() {
        let all = named(&["AlfieMount", "Mounty", "Al"]);
        let slot = |wanted: &str| find(&all, wanted).map(|(slot, _)| slot).ok();
        assert_eq!(slot("Alfie"), Some(2));
        assert_eq!(slot("alfiemount"), Some(2));
        assert_eq!(slot("mount"), Some(3));
        assert_eq!(slot("al"), Some(4));
        assert_eq!(slot("iemo"), Some(2));
        assert_eq!(slot("Bob"), None);
        assert_eq!(slot("m"), Some(3));
        assert_eq!(slot("o"), None);
        assert_eq!(slot(""), None);
    }

    #[test]
    fn the_only_other_player_needs_no_name() {
        assert_eq!(
            find(&named(&["AlfieMount"]), "").map(|(slot, _)| slot),
            Ok(2)
        );
        assert!(find(&[], "Alfie").is_err());
    }
}

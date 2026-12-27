use super::held;
use super::player::{self, HOST, PLAYERS, Vector};
use super::{Edit, cutters};
use crate::{Ptr, Text, console::log};
use std::ffi::CStr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const CLASS: &str = "infra_coop_button";
const STOCK_CLASS: &CStr = c"infra_button";
const FACTORY_SLOT: usize = 0x0059_AD54;
const FACTORY: usize = 0x0024_09D0;
const HAMMER_ID: usize = 0x204;
const LOCKED: usize = 0x410;
const HELD: usize = 0x570;
const MINS: usize = 0xE8 + 0x08;
const MAXS: usize = 0xE8 + 0x14;
const BUTTONS: usize = 0xB50;
const USE_KEY: u32 = 0x20;
const REACH: f32 = 128.0;

static FACTORY_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

type Factory = unsafe extern "thiscall" fn(Ptr, Text) -> Ptr;

pub(super) const EDITS: &[Edit] = &[Edit::hook(
    FACTORY_SLOT,
    FACTORY,
    || factory as *const () as usize,
    &FACTORY_ORIGINAL,
)];

unsafe extern "thiscall" fn factory(this: Ptr, class: Text) -> Ptr {
    let original: Factory =
        unsafe { std::mem::transmute(FACTORY_ORIGINAL.load(Ordering::Acquire)) };
    let ours = !class.is_null()
        && unsafe { CStr::from_ptr(class) }
            .to_bytes()
            .eq_ignore_ascii_case(CLASS.as_bytes());
    let class = if ours { STOCK_CLASS.as_ptr() } else { class };
    unsafe { original(this, class) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Kind {
    #[default]
    Hold,
    Together,
    Near,
    Only,
}

#[derive(Clone, Debug, PartialEq)]
struct Rule {
    button: String,
    id: Option<i32>,
    kind: Kind,
    other: String,
    needed: usize,
    hold: Duration,
    delay: Duration,
    window: Duration,
    radius: f32,
    player: usize,
    alone: bool,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            button: String::new(),
            id: None,
            kind: Kind::Hold,
            other: String::new(),
            needed: 0,
            hold: Duration::from_secs(5),
            delay: Duration::ZERO,
            window: Duration::from_secs(1),
            radius: 256.0,
            player: HOST,
            alone: true,
        }
    }
}

impl Rule {
    fn is(&self, name: &str) -> bool {
        !name.is_empty() && self.button.eq_ignore_ascii_case(name)
    }

    fn links(&self, other: &Self) -> bool {
        self.kind == other.kind && (other.is(&self.other) || self.is(&other.other))
    }

    fn need(&self, present: usize) -> usize {
        let need = if self.needed == 0 {
            present
        } else {
            self.needed
        };
        if self.alone {
            need.min(present).max(1)
        } else {
            need.max(2)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Press {
    button: u32,
    group: usize,
    at: Instant,
}

#[derive(Clone, Copy, Debug, Default)]
struct Hand {
    on: Option<u32>,
    down: bool,
    until: Option<Instant>,
    won: bool,
    press: Option<Press>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Holding {
    group: usize,
    since: Instant,
    done: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Kept {
    who: usize,
    button: u32,
    until: Instant,
}

#[derive(Default)]
struct Rules {
    rules: Vec<Rule>,
    groups: Vec<usize>,
    doors: Vec<u32>,
    hands: [Hand; PLAYERS],
    held: Vec<Holding>,
    kept: Vec<Kept>,
}

fn complete(mut rules: Vec<Rule>) -> Vec<Rule> {
    let pairs = |kind| matches!(kind, Kind::Hold | Kind::Together);
    for index in 0..rules.len() {
        let rule = rules[index].clone();
        let missing = !rule.other.is_empty() && !rules.iter().any(|known| known.is(&rule.other));
        if pairs(rule.kind) && missing {
            rules.push(Rule {
                button: rule.other.clone(),
                id: None,
                other: rule.button.clone(),
                ..rule
            });
        }
    }
    rules
}

fn groups(rules: &[Rule]) -> Vec<usize> {
    let mut groups: Vec<usize> = (0..rules.len()).collect();
    for i in 0..rules.len() {
        for k in 0..i {
            if rules[i].links(&rules[k]) {
                let (low, high) = (groups[i].min(groups[k]), groups[i].max(groups[k]));
                for group in groups.iter_mut().filter(|group| **group == high) {
                    *group = low;
                }
            }
        }
    }
    groups
}

impl Rules {
    fn find(&self, name: &[u8], id: i32) -> Option<usize> {
        self.rules.iter().position(|rule| {
            rule.id.is_none_or(|own| own == id)
                && name.eq_ignore_ascii_case(rule.button.as_bytes())
                && (rule.id.is_some() || !name.is_empty())
        })
    }

    unsafe fn of(&self, button: Ptr) -> Option<usize> {
        let id = unsafe { *button.byte_add(HAMMER_ID).cast::<i32>() };
        self.find(unsafe { player::name(button) }.to_bytes(), id)
    }

    fn keep(&mut self, pressing: &[(usize, u32)], delay: Duration, now: Instant) {
        if delay.is_zero() {
            return;
        }
        for &(who, button) in pressing {
            self.kept.retain(|kept| kept.button != button);
            self.kept.push(Kept {
                who,
                button,
                until: now + delay,
            });
        }
    }

    fn members(&self, group: usize) -> impl Iterator<Item = &Rule> {
        let rules = self.rules.iter().zip(&self.groups);
        rules
            .filter(move |&(_, own)| *own == group)
            .map(|(rule, _)| rule)
    }

    fn longest(&self, group: usize, time: impl Fn(&Rule) -> Duration) -> Duration {
        self.members(group).map(time).max().unwrap_or_default()
    }

    fn with_others(&self, group: usize, pressing: &[(usize, u32)]) -> Vec<(usize, u32)> {
        let mut all = pressing.to_vec();
        let Some(&(who, _)) = pressing.first() else {
            return all;
        };
        for (&door, _) in self
            .doors
            .iter()
            .zip(&self.groups)
            .filter(|&(&door, own)| *own == group && door != u32::MAX)
        {
            if all.iter().all(|&(_, known)| known != door) {
                all.push((who, door));
            }
        }
        all
    }

    fn progress(&mut self, group: usize, enough: bool, now: Instant) -> Option<bool> {
        let time = self.longest(group, |rule| rule.hold);
        let known = self.held.iter().position(|held| held.group == group);
        if !enough {
            if let Some(known) = known {
                self.held.remove(known);
            }
            return None;
        }
        let known = known.unwrap_or_else(|| {
            self.held.push(Holding {
                group,
                since: now,
                done: false,
            });
            self.held.len() - 1
        });
        let held = &mut self.held[known];
        if now.duration_since(held.since) < time {
            return None;
        }
        Some(!std::mem::replace(&mut held.done, true))
    }

    fn enough(&self, group: usize, present: usize, pressing: &[(usize, u32)]) -> bool {
        let mut buttons: Vec<u32> = pressing.iter().map(|&(_, button)| button).collect();
        buttons.sort_unstable();
        buttons.dedup();
        let need = self.rules[group].need(present);
        pressing.len() >= need && buttons.len() >= need.min(self.members(group).count())
    }

    fn lately(&self, group: usize, now: Instant) -> Vec<(usize, u32)> {
        let window = self.longest(group, |rule| rule.window);
        let presses = self.hands.iter().enumerate();
        presses
            .filter_map(|(who, hand)| Some((who, hand.press?)))
            .filter(|(_, press)| press.group == group && now.duration_since(press.at) <= window)
            .map(|(who, press)| (who, press.button))
            .collect()
    }

    fn holding(&self, group: usize) -> Vec<(usize, u32)> {
        let hands = self.hands.iter().enumerate();
        hands
            .filter_map(|(who, hand)| {
                let press = hand.press.filter(|press| press.group == group)?;
                (hand.on == Some(press.button)).then_some((who, press.button))
            })
            .collect()
    }
}

enum Answer {
    Press,
    Refuse,
    Ignore,
    All(Vec<(usize, u32)>),
}

static RULES: Mutex<Option<Rules>> = Mutex::new(None);

fn parse(entities: &str) -> Vec<Rule> {
    let mut rules = Vec::new();
    let (mut ours, mut rule) = (false, Rule::default());
    for line in entities.lines() {
        let mut quoted = line.split('"');
        let (key, value) = match (line.trim(), quoted.nth(1), quoted.nth(1)) {
            ("{", ..) => {
                (ours, rule) = (false, Rule::default());
                continue;
            }
            ("}", ..) => {
                if ours && (rule.id.is_some() || !rule.button.is_empty()) {
                    rules.push(std::mem::take(&mut rule));
                }
                continue;
            }
            (_, Some(key), Some(value)) => (key, value),
            _ => continue,
        };
        let whole = || value.trim().parse::<usize>().ok();
        let part = || {
            let number = value.trim().parse::<f32>().ok();
            number.filter(|x| x.is_finite() && *x > 0.0)
        };
        match key {
            "classname" => ours = value == CLASS,
            "hammerid" => rule.id = value.trim().parse().ok(),
            "rule" => {
                rule.kind = match whole() {
                    Some(1) => Kind::Together,
                    Some(2) => Kind::Near,
                    Some(3) => Kind::Only,
                    _ => Kind::Hold,
                }
            }
            "targetname" => rule.button = value.to_owned(),
            "other" => rule.other = value.to_owned(),
            "hold" => {
                let time = value.trim().parse::<f32>().ok();
                let time = time.filter(|x| x.is_finite() && *x >= 0.0);
                rule.hold = Duration::from_secs_f32(time.unwrap_or(5.0).min(600.0));
            }
            "pressdelay" => {
                rule.delay = Duration::from_secs_f32(part().unwrap_or(0.0).min(600.0));
            }
            "needed" => rule.needed = whole().unwrap_or(0).min(PLAYERS),
            "window" => rule.window = Duration::from_secs_f32(part().unwrap_or(1.0).min(60.0)),
            "radius" => rule.radius = part().unwrap_or(256.0),
            "player" => rule.player = whole().unwrap_or(HOST).clamp(HOST, PLAYERS),
            "alone" => rule.alone = whole() != Some(0),
            _ => {}
        }
    }
    rules
}

pub(super) fn begin(entities: &str) {
    let rules = complete(parse(entities));
    if !rules.is_empty() {
        log(&format!(
            "button: {} co-op button(s) in this map",
            rules.len()
        ));
    }
    if let Ok(mut state) = RULES.lock() {
        *state = (!rules.is_empty()).then(|| Rules {
            groups: groups(&rules),
            rules,
            ..Rules::default()
        });
    }
}

fn apart(at: Vector, mins: Vector, maxs: Vector) -> f32 {
    (0..3)
        .map(|i| (mins[i] - at[i]).max(at[i] - maxs[i]).max(0.0).powi(2))
        .sum::<f32>()
        .sqrt()
}

unsafe fn distance(button: Ptr, player: Ptr) -> f32 {
    unsafe {
        let corner = |offset| *button.byte_add(offset).cast::<Vector>();
        let at = player::seen_from(button, player::eyes(player).0);
        apart(at, corner(MINS), corner(MAXS))
    }
}

unsafe fn present() -> Vec<(usize, Ptr)> {
    unsafe { player::everyone() }
        .filter(|&(_, player)| unsafe { player::alive(player) })
        .collect()
}

unsafe fn doors(rules: &mut Rules) {
    let known = rules
        .doors
        .iter()
        .all(|&door| unsafe { player::from_handle(door) }.is_some());
    if known && rules.doors.len() == rules.rules.len() {
        return;
    }
    rules.doors = vec![u32::MAX; rules.rules.len()];
    let Some(base) = player::server() else { return };
    for entity in unsafe { held::entities(base) } {
        if unsafe { cutters::is_button(entity) }
            && let Some(index) = unsafe { rules.of(entity) }
        {
            rules.doors[index] = unsafe { player::handle(entity) };
        }
    }
}

unsafe fn answer(rules: &mut Rules, index: usize, button: Ptr, slot: usize) -> Answer {
    let who = slot - HOST;
    let rule = rules.rules[index].clone();
    let handle = unsafe { player::handle(button) };
    let begins = rules.hands[who].on != Some(handle) || !rules.hands[who].down;
    if !begins {
        return if rules.hands[who].won {
            Answer::Press
        } else {
            Answer::Ignore
        };
    }
    let now = Instant::now();
    rules.hands[who].on = Some(handle);
    rules.hands[who].down = true;
    rules.hands[who].until = (rule.kind == Kind::Hold).then(|| now + rule.delay);
    rules.hands[who].won = false;
    let here = unsafe { present() };
    let allowed = match rule.kind {
        Kind::Near => {
            (rule.alone || here.len() > 1)
                && here
                    .iter()
                    .all(|&(_, other)| unsafe { distance(button, other) } <= rule.radius)
        }
        Kind::Only => {
            let there = unsafe { player::connected(rule.player) }.is_some();
            slot == rule.player || rule.alone && !there
        }
        Kind::Together | Kind::Hold => {
            let group = rules.groups[index];
            rules.hands[who].press = Some(Press {
                button: handle,
                group,
                at: now,
            });
            if rule.kind == Kind::Hold {
                let ready = rules.enough(group, here.len(), &rules.holding(group));
                return if ready {
                    Answer::Ignore
                } else {
                    Answer::Refuse
                };
            }
            let pressing = rules.lately(group, now);
            if !rules.enough(group, here.len(), &pressing) {
                return Answer::Refuse;
            }
            for &(who, button) in &pressing {
                let hand = &mut rules.hands[who];
                hand.press = None;
                hand.won = hand.on == Some(button);
            }
            unsafe { doors(rules) };
            let all = rules.with_others(group, &pressing);
            let delay = rules.longest(group, |rule| rule.delay);
            rules.keep(&all, delay, now);
            return Answer::All(all);
        }
    };
    rules.hands[who].won = allowed;
    if allowed {
        rules.keep(&[(who, handle)], rule.delay, now);
        Answer::Press
    } else {
        Answer::Refuse
    }
}

unsafe fn refuse(button: Ptr, press: impl FnOnce()) {
    let lock = unsafe { button.byte_add(LOCKED).cast::<bool>() };
    let before = unsafe { lock.replace(true) };
    press();
    unsafe { *lock = before };
}

unsafe fn press_all(pressing: &[(usize, u32)], first: bool) {
    for &(who, button) in pressing {
        let there = unsafe { (player::from_handle(button), player::connected(who + HOST)) };
        let (Some(button), Some(player)) = there else {
            continue;
        };
        unsafe {
            if first {
                *button.byte_add(HELD).cast::<bool>() = false;
            }
            cutters::press(button, player);
        }
    }
}

pub(super) unsafe fn pressed(button: Ptr, user: Ptr, press: impl FnOnce()) {
    let slot = unsafe { player::slot_of_entity(user) };
    let locked = unsafe { *button.byte_add(LOCKED).cast::<bool>() };
    let answer = {
        let Ok(mut state) = RULES.lock() else {
            return press();
        };
        let found = state
            .as_mut()
            .filter(|_| slot != 0 && !locked)
            .and_then(|rules| Some((unsafe { rules.of(button) }?, rules)));
        match found {
            None => Answer::Press,
            Some((index, rules)) => unsafe { answer(rules, index, button, slot) },
        }
    };
    match answer {
        Answer::Press => press(),
        Answer::Ignore => {}
        Answer::Refuse => {
            log(&format!("button: refused for player {slot}"));
            unsafe { refuse(button, press) };
        }
        Answer::All(pressing) => {
            log(&format!("button: {} pressed together", pressing.len()));
            unsafe { press_all(&pressing, true) };
        }
    }
}

pub(super) unsafe fn frame() {
    let mut due = Vec::new();
    {
        let Ok(mut state) = RULES.lock() else { return };
        let Some(rules) = state.as_mut() else { return };
        let here = unsafe { present() };
        let now = Instant::now();
        rules.kept.retain(|kept| now < kept.until);
        for kept in &rules.kept {
            due.push((vec![(kept.who, kept.button)], false));
        }
        for (who, hand) in rules.hands.iter_mut().enumerate() {
            let Some(button) = hand.on else { continue };
            let stays = here
                .iter()
                .find(|(slot, _)| *slot == who + HOST)
                .is_some_and(|&(_, player)| unsafe {
                    let keys = *player.byte_add(BUTTONS).cast::<u32>();
                    keys & USE_KEY != 0
                        && player::from_handle(button)
                            .is_some_and(|button| distance(button, player) < REACH)
                });
            hand.down &= stays;
            let there = unsafe { player::connected(who + HOST) }.is_some();
            let lasts = there && hand.until.is_some_and(|until| now < until);
            if !stays && !lasts {
                hand.on = None;
                hand.won = false;
            }
        }
        for group in 0..rules.rules.len() {
            if rules.rules[group].kind != Kind::Hold || rules.groups[group] != group {
                continue;
            }
            let holding = rules.holding(group);
            let enough = !holding.is_empty() && rules.enough(group, here.len(), &holding);
            let before = rules.held.iter().any(|held| held.group == group);
            let first = rules.progress(group, enough, now);
            if enough != before {
                let what = if enough {
                    "all hold on"
                } else {
                    "somebody let go"
                };
                log(&format!("button: {what}"));
            }
            if let Some(first) = first {
                if first {
                    log("button: held long enough");
                    unsafe { doors(rules) };
                }
                due.push((rules.with_others(group, &holding), first));
            }
        }
    }
    for (holding, first) in due {
        unsafe { press_all(&holding, first) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = "{\n\"classname\" \"infra_coop_button\"\n\"targetname\" \"a\"\n\
        \"rule\" \"1\"\n\"other\" \"B\"\n\"window\" \"2.5\"\n}\n\
        {\n\"targetname\" \"b\"\n\"rule\" \"1\"\n\"classname\" \"infra_coop_button\"\n}\n\
        {\n\"classname\" \"infra_coop_button\"\n\"targetname\" \"c\"\n\"hammerid\" \"77\"\n\"other\" \"e\"\n\
        \"hold\" \"3\"\n\"needed\" \"3\"\n\"alone\" \"0\"\n}\n\
        {\n\"classname\" \"infra_coop_button\"\n\"targetname\" \"d\"\n\"pressdelay\" \"4\"\n\"rule\" \"3\"\n\
        \"player\" \"2\"\n\"radius\" \"rubbish\"\n}\n\
        {\n\"classname\" \"infra_coop_button\"\n\"rule\" \"3\"\n}\n\
        {\n\"classname\" \"infra_button\"\n\"button\" \"x\"\n}\n";

    fn rules() -> Rules {
        let rules = complete(parse(MAP));
        Rules {
            groups: groups(&rules),
            rules,
            ..Rules::default()
        }
    }

    #[test]
    fn a_map_says_how_its_buttons_work() {
        let rules = rules();
        assert_eq!(rules.rules.len(), 5);
        assert_eq!(rules.longest(0, |rule| rule.window).as_millis(), 2500);
        assert_eq!(
            (rules.rules[2].kind, rules.rules[2].needed),
            (Kind::Hold, 3)
        );
        assert_eq!(
            (rules.rules[3].kind, rules.rules[3].player),
            (Kind::Only, 2)
        );
        assert_eq!(rules.rules[3].radius, 256.0);
        assert_eq!(rules.find(b"B", 9), Some(1));
        assert_eq!(rules.groups, [0, 0, 2, 3, 2]);
        assert_eq!(rules.members(0).count(), 2);
    }

    #[test]
    fn the_other_button_needs_no_rule_of_its_own() {
        let rules = rules();
        let other = &rules.rules[rules.find(b"e", 9).unwrap()];
        assert_eq!((other.kind, other.needed), (Kind::Hold, 3));
        assert_eq!(other.hold, Duration::from_secs(3));
    }

    #[test]
    fn it_has_to_be_held_for_all_of_the_time() {
        let mut rules = rules();
        let now = Instant::now();
        let after = |secs| now + Duration::from_secs(secs);
        assert_eq!(rules.progress(2, true, now), None);
        assert_eq!(rules.progress(2, true, after(2)), None);
        assert_eq!(rules.progress(2, false, after(2)), None);
        assert_eq!(rules.progress(2, true, after(3)), None);
        assert_eq!(rules.progress(2, true, after(5)), None);
        assert_eq!(rules.progress(2, true, after(6)), Some(true));
        assert_eq!(rules.progress(2, true, after(7)), Some(false));
        assert_eq!(rules.progress(2, false, after(8)), None);
        assert_eq!(rules.progress(2, true, after(9)), None);
    }

    #[test]
    fn it_takes_different_players_on_different_buttons() {
        let rules = rules();
        assert!(!rules.enough(0, 2, &[(0, 10)]));
        assert!(!rules.enough(0, 2, &[(0, 10), (1, 10)]));
        assert!(rules.enough(0, 2, &[(0, 10), (1, 11)]));
        assert!(!rules.enough(0, 3, &[(0, 10), (1, 11)]));
        assert!(rules.enough(0, 3, &[(0, 10), (1, 11), (2, 11)]));
        assert!(rules.enough(0, 1, &[(0, 10)]));
    }

    #[test]
    fn fewer_players_are_enough_only_if_the_map_says_so() {
        let rules = rules();
        assert_eq!(rules.rules[0].need(1), 1);
        assert_eq!((rules.rules[2].need(1), rules.rules[2].need(2)), (3, 3));
        let everyone = Rule {
            alone: false,
            ..Rule::default()
        };
        assert_eq!((everyone.need(1), everyone.need(4)), (2, 4));
    }

    #[test]
    fn a_press_is_forgotten_after_a_while() {
        let mut rules = rules();
        let now = Instant::now();
        rules.hands[1].press = Some(Press {
            button: 7,
            group: 0,
            at: now,
        });
        assert_eq!(rules.lately(0, now + Duration::from_secs(2)), [(1, 7)]);
        assert!(rules.lately(0, now + Duration::from_secs(3)).is_empty());
        assert!(rules.holding(0).is_empty());
        rules.hands[1].on = Some(7);
        assert_eq!(rules.holding(0), [(1, 7)]);
    }

    #[test]
    fn a_button_is_known_by_its_number_too() {
        let rules = rules();
        assert_eq!(rules.find(b"c", 77), Some(2));
        assert_eq!(rules.find(b"c", 78), None);
        assert_eq!(rules.find(b"", 77), None);
        let nameless = "{\n\"classname\" \"infra_coop_button\"\n\"hammerid\" \"5\"\n}\n";
        let rules = Rules {
            rules: parse(nameless),
            ..Rules::default()
        };
        assert_eq!((rules.find(b"", 5), rules.find(b"", 6)), (Some(0), None));
    }

    #[test]
    fn a_press_lasts_for_the_delay() {
        let mut rules = rules();
        let now = Instant::now();
        assert_eq!(rules.rules[3].delay, Duration::from_secs(4));
        rules.keep(&[(0, 10)], Duration::ZERO, now);
        assert!(rules.kept.is_empty());
        rules.keep(&[(0, 10), (1, 11)], Duration::from_secs(2), now);
        rules.keep(&[(1, 10)], Duration::from_secs(4), now);
        assert_eq!(rules.kept.len(), 2);
        let last = rules.kept[1];
        assert_eq!((last.who, last.until), (1, now + Duration::from_secs(4)));
    }

    #[test]
    fn linked_buttons_all_work_at_once() {
        let mut rules = rules();
        assert_eq!(rules.with_others(0, &[(1, 11)]), [(1, 11)]);
        rules.doors = vec![10, 11, 12, 13, u32::MAX];
        assert_eq!(rules.with_others(0, &[(1, 11)]), [(1, 11), (1, 10)]);
        assert_eq!(rules.with_others(0, &[(0, 10), (1, 11)]).len(), 2);
        assert_eq!(rules.with_others(2, &[(0, 12)]), [(0, 12)]);
    }

    #[test]
    fn the_way_to_a_button_ends_at_its_side() {
        let (mins, maxs) = ([-4.0; 3], [4.0; 3]);
        assert_eq!(apart([0.0; 3], mins, maxs), 0.0);
        assert_eq!(apart([14.0, 0.0, 0.0], mins, maxs), 10.0);
        assert_eq!(apart([7.0, -8.0, 0.0], mins, maxs), 5.0);
    }
}

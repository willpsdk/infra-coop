use super::{Ptr, field};
use crate::talk::stage::lock;
use std::ffi::CStr;
use std::sync::Mutex;

pub(super) const JOINTS: usize = 59;
const BONE: usize = 216;
const FLAGS: usize = 160;

const NAMES: [&CStr; JOINTS] = [
    c"Bip001_root",
    c"Bip001 Pelvis",
    c"Bip001 Spine",
    c"Bip001 L Thigh",
    c"Bip001 L Calf",
    c"Bip001 L Foot",
    c"Bip001 R Thigh",
    c"Bip001 R Calf",
    c"Bip001 R Foot",
    c"Bip001 Spine1",
    c"Bip001 Spine2",
    c"Bip001 Neck",
    c"Bip001 Head",
    c"Bip001 L Clavicle",
    c"Bip001 L UpperArm",
    c"Bip001 L Forearm",
    c"Bip001 L Hand",
    c"Bip001 R Clavicle",
    c"Bip001 R UpperArm",
    c"Bip001 R Forearm",
    c"Bip001 R Hand",
    c"Bip001 L Finger4",
    c"Bip001 L Finger41",
    c"Bip001 L Finger42",
    c"Bip001 L Finger43",
    c"Bip001 L Finger3",
    c"Bip001 L Finger31",
    c"Bip001 L Finger32",
    c"Bip001 L Finger33",
    c"Bip001 L Finger2",
    c"Bip001 L Finger21",
    c"Bip001 L Finger22",
    c"Bip001 L Finger23",
    c"Bip001 L Finger1",
    c"Bip001 L Finger11",
    c"Bip001 L Finger12",
    c"Bip001 L Finger13",
    c"Bip001 L Finger0",
    c"Bip001 L Finger01",
    c"Bip001 L Finger02",
    c"Bip001 R Finger4",
    c"Bip001 R Finger41",
    c"Bip001 R Finger42",
    c"Bip001 R Finger43",
    c"Bip001 R Finger3",
    c"Bip001 R Finger31",
    c"Bip001 R Finger32",
    c"Bip001 R Finger33",
    c"Bip001 R Finger2",
    c"Bip001 R Finger21",
    c"Bip001 R Finger22",
    c"Bip001 R Finger23",
    c"Bip001 R Finger1",
    c"Bip001 R Finger11",
    c"Bip001 R Finger12",
    c"Bip001 R Finger13",
    c"Bip001 R Finger0",
    c"Bip001 R Finger01",
    c"Bip001 R Finger02",
];
const OTHER_ROOT: &CStr = c"Bip001";

#[derive(Clone, Copy)]
pub(super) struct Rig {
    pub model: usize,
    pub order: [usize; JOINTS],
    pub woman: bool,
}

struct Known {
    model: usize,
    checksum: i32,
    order: Option<[usize; JOINTS]>,
    woman: bool,
}

static KNOWN: Mutex<Vec<Known>> = Mutex::new(Vec::new());
const MOST: usize = 16;

fn order(bones: &[&CStr]) -> Option<[usize; JOINTS]> {
    let mut order = [0; JOINTS];
    for (at, name) in order.iter_mut().zip(NAMES) {
        let place = |name: &CStr| bones.iter().position(|&bone| bone == name);
        *at = place(name).or_else(|| (name == NAMES[0]).then(|| place(OTHER_ROOT)).flatten())?;
    }
    Some(order)
}

unsafe fn bone(model: Ptr, index: usize) -> Ptr {
    unsafe { model.byte_add(field::<u32>(model, 0xA0) as usize + index * BONE) }
}

pub(super) unsafe fn of(hdr: Ptr) -> Option<Rig> {
    let model = unsafe { field::<Ptr>(hdr, 0) };
    if model.is_null() {
        return None;
    }
    let checksum = unsafe { field::<i32>(model, 8) };
    let mut known = lock(&KNOWN);
    let found = known
        .iter()
        .find(|one| one.model == model as usize && one.checksum == checksum);
    let (order, woman) = match found {
        Some(one) => (one.order, one.woman),
        None => {
            let count = unsafe { field::<i32>(model, 0x9C) }.clamp(0, 128) as usize;
            let names: Vec<&CStr> = (0..count)
                .map(|index| unsafe {
                    let bone = bone(model, index);
                    CStr::from_ptr(bone.byte_add(field::<u32>(bone, 0) as usize).cast())
                })
                .collect();
            let order = order(&names);
            let woman = names.contains(&OTHER_ROOT);
            if known.len() >= MOST {
                known.remove(0);
            }
            known.push(Known {
                model: model as usize,
                checksum,
                order,
                woman,
            });
            (order, woman)
        }
    };
    order.map(|order| Rig {
        model: model as usize,
        order,
        woman,
    })
}

impl Rig {
    pub unsafe fn wanted(&self, joint: usize, mask: u32) -> bool {
        let bone = unsafe { bone(self.model as Ptr, self.order[joint]) };
        unsafe { field::<u32>(bone, FLAGS) & mask != 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bones_are_found_in_any_order() {
        let mut bones = NAMES;
        assert_eq!(order(&bones), Some(std::array::from_fn(|i| i)));
        bones.reverse();
        assert_eq!(order(&bones), Some(std::array::from_fn(|i| JOINTS - 1 - i)));
        bones[JOINTS - 1] = OTHER_ROOT;
        assert_eq!(order(&bones).map(|order| order[0]), Some(JOINTS - 1));
        assert_eq!(order(&bones[1..]), None);
    }
}

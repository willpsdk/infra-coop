//! The microphones and headphones of the computer, through Windows' own sound
//! system: which there are, and streams of samples from one and to the other.

use super::dsp::RATE;
use super::mixer::Layout;
use std::ffi::c_void;
use std::ptr::{null, null_mut};

type Object = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct Id(u32, u16, u16, [u8; 8]);

const DEVICES: Id = Id(
    0xBCDE_0395,
    0xE52F,
    0x467C,
    [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
);
const ENUMERATOR: Id = Id(
    0xA956_64D2,
    0x9614,
    0x4F35,
    [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
);
const CLIENT: Id = Id(
    0x1CB9_AD4C,
    0xDBFA,
    0x4C32,
    [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
);
const CLIENT_2: Id = Id(
    0x7267_78CD,
    0xF60A,
    0x4EDA,
    [0x82, 0xDE, 0xE4, 0x76, 0x10, 0xCD, 0x78, 0xAA],
);
const RENDER: Id = Id(
    0xF294_ACFC,
    0x3146,
    0x4483,
    [0xA7, 0xBF, 0xAD, 0xDC, 0xA7, 0xC2, 0x60, 0xE2],
);
const CAPTURE: Id = Id(
    0xC8AD_BD64,
    0xE71E,
    0x48A0,
    [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17],
);
const FLOATS: Id = Id(3, 0, 0x10, [0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71]);

#[repr(C)]
struct Key {
    group: Id,
    number: u32,
}

const NAME: Key = Key {
    group: Id(
        0xA45C_254E,
        0xDF1C,
        0x4EFD,
        [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    ),
    number: 14,
};
const SHAPE: Key = Key {
    group: Id(
        0x1DA5_D803,
        0xD492,
        0x4EDD,
        [0x8C, 0x23, 0xE0, 0xC0, 0xFF, 0xEE, 0x7F, 0x0E],
    ),
    number: 0,
};

#[repr(C, align(8))]
struct Value {
    kind: u16,
    spare: [u16; 3],
    text: *const u16,
    more: u32,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Format {
    kind: u16,
    channels: u16,
    rate: u32,
    bytes: u32,
    block: u16,
    bits: u16,
    more: u16,
    used: u16,
    mask: u32,
    sort: Id,
}

#[repr(C)]
struct Properties {
    size: u32,
    offload: i32,
    category: i32,
    options: i32,
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *const c_void, model: u32) -> i32;
    fn CoCreateInstance(
        class: *const Id,
        outer: Object,
        context: u32,
        id: *const Id,
        out: *mut Object,
    ) -> i32;
    fn CoTaskMemFree(memory: *const c_void);
    fn PropVariantClear(value: *mut Value) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateEventA(security: *const c_void, manual: i32, set: i32, name: *const i8)
    -> *mut c_void;
    fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

/// Something of Windows' that is let go of in the end.
struct Held(Object);

impl Held {
    // The method of a COM object in so many places of its table.
    unsafe fn method<F: Copy>(&self, index: usize) -> F {
        const { assert!(size_of::<F>() == size_of::<usize>()) }
        unsafe { std::mem::transmute_copy(&*(*self.0.cast::<*const *const c_void>()).add(index)) }
    }

    unsafe fn made(result: i32, object: Object) -> Option<Self> {
        (result >= 0 && !object.is_null()).then_some(Self(object))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        unsafe {
            let release: unsafe extern "system" fn(Object) -> u32 = self.method(2);
            release(self.0);
        }
    }
}

fn enumerator() -> Option<Held> {
    unsafe {
        // Whatever this thread is already set up as will do.
        CoInitializeEx(null(), 0);
        let mut out = null_mut();
        let result = CoCreateInstance(&DEVICES, null_mut(), 1, &ENUMERATOR, &mut out);
        Held::made(result, out)
    }
}

unsafe fn text(from: *const u16) -> Vec<u16> {
    let mut length = 0;
    unsafe {
        while !from.is_null() && *from.add(length) != 0 && length < 1024 {
            length += 1;
        }
        if from.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(from, length).to_vec()
        }
    }
}

/// A microphone, and the name that Windows shows for it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Microphone {
    pub id: String,
    pub name: String,
}

unsafe fn id_of(device: &Held) -> Option<String> {
    unsafe {
        let mut id = null();
        let get: unsafe extern "system" fn(Object, *mut *const u16) -> i32 = device.method(5);
        if get(device.0, &mut id) < 0 {
            return None;
        }
        let found = String::from_utf16_lossy(&text(id));
        CoTaskMemFree(id.cast());
        Some(found)
    }
}

// What Windows knows about a device, if it is of the right kind.
unsafe fn property<T>(
    device: &Held,
    key: &Key,
    kind: u16,
    read: impl FnOnce(&Value) -> T,
) -> Option<T> {
    unsafe {
        let mut store = null_mut();
        let open: unsafe extern "system" fn(Object, u32, *mut Object) -> i32 = device.method(4);
        let store = Held::made(open(device.0, 0, &mut store), store)?;
        let mut value = Value {
            kind: 0,
            spare: [0; 3],
            text: null(),
            more: 0,
        };
        let get: unsafe extern "system" fn(Object, *const Key, *mut Value) -> i32 = store.method(5);
        let found = get(store.0, key, &mut value) >= 0 && value.kind == kind;
        let result = found.then(|| read(&value));
        PropVariantClear(&mut value);
        result
    }
}

unsafe fn name_of(device: &Held) -> Option<String> {
    const TEXT: u16 = 31;
    unsafe {
        property(device, &NAME, TEXT, |value| {
            String::from_utf16_lossy(&text(value.text))
        })
    }
}

// Whether it is worn on the head, as far as its maker has told Windows.
unsafe fn worn(device: &Held) -> bool {
    const NUMBER: u16 = 19;
    // Headphones and headsets.
    let shape = unsafe { property(device, &SHAPE, NUMBER, |value| value.text as usize) };
    matches!(shape, Some(3 | 5))
}

// All that are plugged in and switched on.
pub(crate) fn microphones() -> Vec<Microphone> {
    let mut found = Vec::new();
    let Some(devices) = enumerator() else {
        return found;
    };
    unsafe {
        let mut list = null_mut();
        let all: unsafe extern "system" fn(Object, i32, u32, *mut Object) -> i32 =
            devices.method(3);
        let Some(list) = Held::made(all(devices.0, 1, 1, &mut list), list) else {
            return found;
        };
        let mut count = 0;
        let counted: unsafe extern "system" fn(Object, *mut u32) -> i32 = list.method(3);
        counted(list.0, &mut count);
        for i in 0..count.min(64) {
            let mut device = null_mut();
            let item: unsafe extern "system" fn(Object, u32, *mut Object) -> i32 = list.method(4);
            let Some(device) = Held::made(item(list.0, i, &mut device), device) else {
                continue;
            };
            if let (Some(id), Some(name)) = (id_of(&device), name_of(&device)) {
                found.push(Microphone { id, name });
            }
        }
    }
    found
}

/// An open stream. Dropping it closes it.
struct Stream {
    // In this order, for the service belongs to the client.
    service: Held,
    client: Held,
    event: *mut c_void,
    frames: u32,
    channels: usize,
    mask: u32,
    device: String,
    worn: bool,
}

impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            let stop: unsafe extern "system" fn(Object) -> i32 = self.client.method(11);
            stop(self.client.0);
            CloseHandle(self.event);
        }
    }
}

// The role is the one that games have. A stream for communication would make
// Windows turn everything else down.
unsafe fn default_device(devices: &Held, recording: bool) -> Option<Held> {
    unsafe {
        let mut device = null_mut();
        let get: unsafe extern "system" fn(Object, i32, i32, *mut Object) -> i32 =
            devices.method(4);
        Held::made(get(devices.0, i32::from(recording), 0, &mut device), device)
    }
}

unsafe fn open(recording: bool, id: &str) -> Option<Stream> {
    // Woken when there is something to do, and converted to what is wanted.
    const FLAGS: u32 = 0x4_0000 | 0x8000_0000 | 0x0800_0000;
    const CHAT: i32 = 8;
    const GAME: i32 = 6;
    unsafe {
        let devices = enumerator()?;
        let device = if id.is_empty() {
            default_device(&devices, recording)?
        } else {
            let wide: Vec<u16> = id.encode_utf16().chain([0]).collect();
            let mut device = null_mut();
            let get: unsafe extern "system" fn(Object, *const u16, *mut Object) -> i32 =
                devices.method(5);
            Held::made(get(devices.0, wide.as_ptr(), &mut device), device)?
        };
        type Activate =
            unsafe extern "system" fn(Object, *const Id, u32, *const c_void, *mut Object) -> i32;
        let activate: Activate = device.method(3);
        let mut client = null_mut();
        let newer = activate(device.0, &CLIENT_2, 1, null(), &mut client);
        let newer = Held::made(newer, client);
        if let Some(client) = &newer {
            let set: unsafe extern "system" fn(Object, *const Properties) -> i32 =
                client.method(16);
            let properties = Properties {
                size: size_of::<Properties>() as u32,
                offload: 0,
                category: if recording { CHAT } else { GAME },
                options: 0,
            };
            set(client.0, &properties);
        }
        let client = match newer {
            Some(client) => client,
            None => {
                let mut client = null_mut();
                Held::made(activate(device.0, &CLIENT, 1, null(), &mut client), client)?
            }
        };
        let (mut channels, mut mask) = (1u16, 4u32);
        if !recording {
            let mut own: *const Format = null();
            let mixed: unsafe extern "system" fn(Object, *mut *const Format) -> i32 =
                client.method(8);
            if mixed(client.0, &mut own) < 0 || own.is_null() {
                return None;
            }
            channels = (*own).channels.clamp(1, 8);
            mask = if (*own).kind == 0xFFFE {
                (*own).mask
            } else {
                (1 << channels) - 1
            };
            CoTaskMemFree(own.cast());
        }
        let format = Format {
            kind: 0xFFFE,
            channels,
            rate: RATE as u32,
            bytes: RATE as u32 * 4 * u32::from(channels),
            block: 4 * channels,
            bits: 32,
            more: 22,
            used: 32,
            mask,
            sort: FLOATS,
        };
        type Initialize =
            unsafe extern "system" fn(Object, i32, u32, i64, i64, *const Format, *const Id) -> i32;
        let initialize: Initialize = client.method(3);
        // Room for 60 ms, of which only as much is used as it takes.
        if initialize(client.0, 0, FLAGS, 600_000, 0, &format, null()) < 0 {
            return None;
        }
        let mut frames = 0;
        let size: unsafe extern "system" fn(Object, *mut u32) -> i32 = client.method(4);
        size(client.0, &mut frames);
        let event = CreateEventA(null(), 0, 0, null());
        if event.is_null() {
            return None;
        }
        let woken: unsafe extern "system" fn(Object, *mut c_void) -> i32 = client.method(13);
        woken(client.0, event);
        let mut service = null_mut();
        let serve: unsafe extern "system" fn(Object, *const Id, *mut Object) -> i32 =
            client.method(14);
        let wanted = if recording { &CAPTURE } else { &RENDER };
        let Some(service) = Held::made(serve(client.0, wanted, &mut service), service) else {
            CloseHandle(event);
            return None;
        };
        let stream = Stream {
            service,
            event,
            frames,
            channels: usize::from(channels),
            mask,
            device: id_of(&device)?,
            worn: worn(&device),
            client,
        };
        let start: unsafe extern "system" fn(Object) -> i32 = stream.client.method(10);
        (start(stream.client.0) >= 0).then_some(stream)
    }
}

/// Records from a microphone, one sample after the other.
pub(crate) struct Recorder(Stream);

impl Recorder {
    // The default microphone if there is no id.
    pub fn open(id: &str) -> Option<Self> {
        unsafe { open(true, id) }.map(Self)
    }

    // Waits for the next samples. Fails when the microphone is gone.
    pub fn record(&mut self, out: &mut Vec<f32>) -> bool {
        type Next = unsafe extern "system" fn(
            Object,
            *mut *const f32,
            *mut u32,
            *mut u32,
            *mut u64,
            *mut u64,
        ) -> i32;
        const SILENT: u32 = 2;
        unsafe {
            WaitForSingleObject(self.0.event, 100);
            let service = &self.0.service;
            let waiting: unsafe extern "system" fn(Object, *mut u32) -> i32 = service.method(5);
            let next: Next = service.method(3);
            let done: unsafe extern "system" fn(Object, u32) -> i32 = service.method(4);
            loop {
                let mut count = 0;
                if waiting(service.0, &mut count) < 0 {
                    return false;
                }
                if count == 0 {
                    return true;
                }
                let (mut samples, mut flags) = (null(), 0);
                let (mut place, mut time) = (0, 0);
                if next(
                    service.0,
                    &mut samples,
                    &mut count,
                    &mut flags,
                    &mut place,
                    &mut time,
                ) < 0
                {
                    return false;
                }
                if flags & SILENT != 0 || samples.is_null() {
                    out.resize(out.len() + count as usize, 0.0);
                } else {
                    out.extend_from_slice(std::slice::from_raw_parts(samples, count as usize));
                }
                done(service.0, count);
            }
        }
    }
}

/// Plays on whatever Windows plays on by default.
pub(crate) struct Player {
    stream: Stream,
    checked: u32,
}

impl Player {
    pub fn open() -> Option<Self> {
        Some(Self {
            stream: unsafe { open(false, "") }?,
            checked: 0,
        })
    }

    pub fn channels(&self) -> usize {
        self.stream.channels
    }

    // Where the speakers stand, if there are any.
    pub fn layout(&self, headphones: bool) -> Layout {
        let mask = self.stream.mask;
        if headphones || self.stream.worn || self.stream.channels < 2 {
            return Layout::Headphones;
        }
        // By their bits: front, front centre, low, back, by the middle, side.
        let around = mask & 0x30 != 0 && mask & 0x600 != 0;
        let mut found = Vec::new();
        let mut channel = 0;
        for bit in 0..18 {
            if mask >> bit & 1 == 0 {
                continue;
            }
            let degrees: Option<f32> = match bit {
                0 => Some(-30.0),
                1 => Some(30.0),
                4 => Some(if around { -145.0 } else { -115.0 }),
                5 => Some(if around { 145.0 } else { 115.0 }),
                9 => Some(if around { -90.0 } else { -110.0 }),
                10 => Some(if around { 90.0 } else { 110.0 }),
                _ => None,
            };
            if let Some(degrees) = degrees.filter(|_| channel < self.stream.channels) {
                found.push((channel, degrees.to_radians()));
            }
            channel += 1;
        }
        found.sort_by(|a, b| a.1.total_cmp(&b.1));
        if found.len() < 2 {
            Layout::Headphones
        } else {
            Layout::Speakers(found)
        }
    }

    // Waits until there is room, and has it filled in blocks of so many frames,
    // but never holds more of them than it needs to. Fails when the device is
    // gone or another one took its place.
    pub fn play(&mut self, block: usize, mut fill: impl FnMut(&mut [f32])) -> bool {
        unsafe {
            WaitForSingleObject(self.stream.event, 100);
            self.checked += 1;
            if self.checked.is_multiple_of(150) && !self.current() {
                return false;
            }
            let (client, service) = (&self.stream.client, &self.stream.service);
            let ahead: unsafe extern "system" fn(Object, *mut u32) -> i32 = client.method(6);
            let get: unsafe extern "system" fn(Object, u32, *mut *mut f32) -> i32 =
                service.method(3);
            let done: unsafe extern "system" fn(Object, u32, u32) -> i32 = service.method(4);
            loop {
                let mut waiting = 0;
                if ahead(client.0, &mut waiting) < 0 {
                    return false;
                }
                let goal = (3 * block).min(self.stream.frames as usize);
                if waiting as usize + block > goal {
                    return true;
                }
                let mut samples = null_mut();
                if get(service.0, block as u32, &mut samples) < 0 || samples.is_null() {
                    return false;
                }
                fill(std::slice::from_raw_parts_mut(
                    samples,
                    block * self.stream.channels,
                ));
                done(service.0, block as u32, 0);
            }
        }
    }

    // Whether this is still the device that Windows plays on.
    fn current(&self) -> bool {
        let now =
            enumerator().and_then(|devices| unsafe { id_of(&default_device(&devices, false)?) });
        now.is_none_or(|now| now == self.stream.device)
    }
}

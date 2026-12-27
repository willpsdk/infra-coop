//! The part of the Epic Online Services C interface that co-op uses. The library
//! is loaded only when someone asks for it. It accepts every older layout of its
//! structures, so the versions here may stay behind the library's.

use crate::{Ptr, Text};
use std::ffi::{CString, c_char, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

pub(crate) type User = Ptr;
pub(crate) type Code = i32;

pub(crate) const SUCCESS: Code = 0;
pub(crate) const INVALID_USER: Code = 3;
pub(crate) const NOT_FOUND: Code = 18;
pub(crate) const DUPLICATE: Code = 24;
pub(crate) const ALREADY_IN_LOBBY: Code = 9002;
pub(crate) const FULL: Code = 9004;
pub(crate) const DEVICE_ID: i32 = 10;
pub(crate) const TEXT_ATTRIBUTE: i32 = 3;
pub(crate) const NO_OVERLAY: u64 = 2;
pub(crate) const MAX_PACKET: usize = 1170;
pub(crate) const UNRELIABLE: i32 = 0;
pub(crate) const RELIABLE_ORDERED: i32 = 2;

#[repr(C)]
pub(crate) struct Initialize {
    pub version: i32,
    pub memory: [Ptr; 3],
    pub product: Text,
    pub product_version: Text,
    pub reserved: [Ptr; 3],
}

#[repr(C)]
pub(crate) struct Platform {
    pub version: i32,
    pub reserved: Ptr,
    pub product: Text,
    pub sandbox: Text,
    pub client: Text,
    pub secret: Text,
    pub is_server: i32,
    pub encryption_key: Text,
    pub country: Text,
    pub locale: Text,
    pub deployment: Text,
    pub flags: u64,
    pub cache: Text,
    pub tick_budget: u32,
    pub voice: *const VoiceOptions,
    pub rest: [Ptr; 3],
}

#[repr(C)]
pub(crate) struct VoiceOptions {
    pub version: i32,
    pub windows: *const WindowsVoice,
    pub in_background: i32,
    pub reserved: Ptr,
}

#[repr(C)]
pub(crate) struct WindowsVoice {
    pub version: i32,
    pub library: Text,
}

#[repr(C)]
pub(crate) struct LocalVoice {
    pub version: i32,
    pub flags: u32,
    pub manual_input: i32,
    pub manual_output: i32,
    pub starts_muted: i32,
    pub reserved: Ptr,
}

#[repr(C)]
pub(crate) struct VersionOnly {
    pub version: i32,
}

// Several calls take nothing but one value after the version.
#[repr(C)]
pub(crate) struct One<T> {
    pub version: i32,
    pub value: T,
}

#[repr(C)]
pub(crate) struct Two<A, B> {
    pub version: i32,
    pub first: A,
    pub second: B,
}

#[repr(C)]
pub(crate) struct Peer {
    pub version: i32,
    pub me: User,
    pub other: User,
    pub socket: *const Socket,
}

#[repr(C)]
pub(crate) struct Credentials {
    pub version: i32,
    pub token: Text,
    pub kind: i32,
}

#[repr(C)]
pub(crate) struct LoginInfo {
    pub version: i32,
    pub name: Text,
    pub nsa_token: Text,
}

#[repr(C)]
pub(crate) struct CreateLobby {
    pub version: i32,
    pub me: User,
    pub members: u32,
    pub permission: i32,
    pub presence: i32,
    pub invites: i32,
    pub bucket: Text,
    pub no_host_migration: i32,
    pub voice: i32,
    pub voice_options: *const LocalVoice,
    pub lobby: Text,
    pub join_by_id: i32,
    pub rejoin_needs_invite: i32,
    pub platforms: *const u32,
    pub platform_count: u32,
    pub no_crossplay: i32,
    pub voice_join: i32,
}

#[repr(C)]
pub(crate) struct JoinLobby {
    pub version: i32,
    pub lobby: Text,
    pub me: User,
    pub presence: i32,
    pub voice_options: *const LocalVoice,
    pub no_crossplay: i32,
    pub voice_join: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) union Value {
    pub text: Text,
    pub number: i64,
}

#[repr(C)]
pub(crate) struct AttributeData {
    pub version: i32,
    pub key: Text,
    pub value: Value,
    pub kind: i32,
}

#[repr(C)]
pub(crate) struct Attribute {
    pub version: i32,
    pub data: *const AttributeData,
    pub visibility: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Socket {
    pub version: i32,
    pub name: [c_char; 33],
}

#[repr(C)]
pub(crate) struct Send {
    pub version: i32,
    pub me: User,
    pub other: User,
    pub socket: *const Socket,
    pub channel: u8,
    pub size: u32,
    pub data: *const u8,
    pub allow_delay: i32,
    pub reliability: i32,
    pub no_auto_accept: i32,
}

#[repr(C)]
pub(crate) struct Receive {
    pub version: i32,
    pub me: User,
    pub room: u32,
    pub channel: *const u8,
}

// Samples of a voice, one after another for each channel.
#[repr(C)]
pub(crate) struct Buffer {
    pub version: i32,
    pub samples: *mut i16,
    pub count: u32,
    pub rate: u32,
    pub channels: u32,
}

#[repr(C)]
pub(crate) struct SendVoice {
    pub version: i32,
    pub me: User,
    pub room: Text,
    pub buffer: *const Buffer,
}

#[repr(C)]
pub(crate) struct BeforeRender {
    pub version: i32,
    pub me: User,
    pub room: Text,
    pub unmixed: i32,
}

#[repr(C)]
pub(crate) struct Heard {
    pub data: Ptr,
    pub me: User,
    pub room: Text,
    pub buffer: *const Buffer,
    pub from: User,
}

// Every answer starts with these two, and `subject` where there is one.
#[repr(C)]
pub(crate) struct Answer {
    pub result: Code,
    pub data: Ptr,
    pub subject: Ptr,
    pub continuance: Ptr,
}

#[repr(C)]
pub(crate) struct Request {
    pub data: Ptr,
    pub me: User,
    pub other: User,
    pub socket: *const Socket,
}

// Checked against the 32-bit layout: eight-byte values are aligned to eight.
const _: () = assert!(size_of::<Initialize>() == 36);
const _: () = assert!(size_of::<Platform>() == 80);
const _: () = assert!(std::mem::offset_of!(Platform, flags) == 48);
const _: () = assert!(size_of::<AttributeData>() == 24);
const _: () = assert!(size_of::<CreateLobby>() == 68);
const _: () = assert!(size_of::<Send>() == 40);

pub(crate) type Done = unsafe extern "system" fn(*const Answer);
pub(crate) type Asked = unsafe extern "system" fn(*const Request);
pub(crate) type Hear = unsafe extern "system" fn(*const Heard);

unsafe extern "system" {
    fn LoadLibraryW(path: *const u16) -> Ptr;
    fn GetProcAddress(module: Ptr, name: Text) -> *const c_void;
}

// Functions of the 32-bit library carry the size of their arguments in the name.
fn find(module: Ptr, name: &str, arguments: usize) -> Result<Ptr, String> {
    [format!("_{name}@{}", arguments * 4), name.into()]
        .into_iter()
        .filter_map(|name| CString::new(name).ok())
        .map(|name| unsafe { GetProcAddress(module, name.as_ptr()) })
        .find(|address| !address.is_null())
        .map(<*const c_void>::cast_mut)
        .ok_or_else(|| format!("{name} is missing from the Epic library"))
}

macro_rules! functions {
    (@one $type:ty) => { () };
    ($($field:ident = $name:literal ($($arg:ty),*) $(-> $result:ty)?;)*) => {
        #[derive(Clone, Copy)]
        pub(crate) struct Api {
            $(pub $field: unsafe extern "system" fn($($arg),*) $(-> $result)?,)*
        }

        impl Api {
            pub(crate) fn load(path: &Path) -> Result<Api, String> {
                let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
                let module = unsafe { LoadLibraryW(wide.as_ptr()) };
                if module.is_null() {
                    return Err(format!("could not load {}", path.display()));
                }
                Ok(Api {
                    $($field: {
                        let count = <[()]>::len(&[$(functions!(@one $arg)),*]);
                        unsafe {
                            std::mem::transmute::<
                                Ptr,
                                unsafe extern "system" fn($($arg),*) $(-> $result)?,
                            >(find(module, $name, count)?)
                        }
                    },)*
                })
            }
        }
    };
}

functions! {
    initialize = "EOS_Initialize"(*const Initialize) -> Code;
    result_text = "EOS_EResult_ToString"(Code) -> Text;
    create_platform = "EOS_Platform_Create"(*const Platform) -> Ptr;
    tick = "EOS_Platform_Tick"(Ptr);
    connect = "EOS_Platform_GetConnectInterface"(Ptr) -> Ptr;
    lobby = "EOS_Platform_GetLobbyInterface"(Ptr) -> Ptr;
    p2p = "EOS_Platform_GetP2PInterface"(Ptr) -> Ptr;
    user_text = "EOS_ProductUserId_ToString"(User, *mut c_char, *mut i32) -> Code;
    create_device = "EOS_Connect_CreateDeviceId"(Ptr, *const One<Text>, Ptr, Done);
    delete_device = "EOS_Connect_DeleteDeviceId"(Ptr, *const VersionOnly, Ptr, Done);
    login = "EOS_Connect_Login"(Ptr, *const Two<*const Credentials, *const LoginInfo>, Ptr, Done);
    create_user = "EOS_Connect_CreateUser"(Ptr, *const One<Ptr>, Ptr, Done);
    on_expiry = "EOS_Connect_AddNotifyAuthExpiration"(Ptr, *const VersionOnly, Ptr, Done) -> u64;
    create_lobby = "EOS_Lobby_CreateLobby"(Ptr, *const CreateLobby, Ptr, Done);
    join_lobby = "EOS_Lobby_JoinLobbyById"(Ptr, *const JoinLobby, Ptr, Done);
    leave_lobby = "EOS_Lobby_LeaveLobby"(Ptr, *const Two<User, Text>, Ptr, Done);
    destroy_lobby = "EOS_Lobby_DestroyLobby"(Ptr, *const Two<User, Text>, Ptr, Done);
    change_lobby = "EOS_Lobby_UpdateLobbyModification"(Ptr, *const Two<User, Text>, *mut Ptr) -> Code;
    add_attribute = "EOS_LobbyModification_AddAttribute"(Ptr, *const Two<*const AttributeData, i32>) -> Code;
    add_member_attribute = "EOS_LobbyModification_AddMemberAttribute"(Ptr, *const Two<*const AttributeData, i32>) -> Code;
    update_lobby = "EOS_Lobby_UpdateLobby"(Ptr, *const One<Ptr>, Ptr, Done);
    free_change = "EOS_LobbyModification_Release"(Ptr);
    details = "EOS_Lobby_CopyLobbyDetailsHandle"(Ptr, *const Two<Text, User>, *mut Ptr) -> Code;
    owner = "EOS_LobbyDetails_GetLobbyOwner"(Ptr, *const VersionOnly) -> User;
    member_count = "EOS_LobbyDetails_GetMemberCount"(Ptr, *const VersionOnly) -> u32;
    member = "EOS_LobbyDetails_GetMemberByIndex"(Ptr, *const One<u32>) -> User;
    attribute = "EOS_LobbyDetails_CopyAttributeByKey"(Ptr, *const One<Text>, *mut *mut Attribute) -> Code;
    member_attribute = "EOS_LobbyDetails_CopyMemberAttributeByKey"(Ptr, *const Two<User, Text>, *mut *mut Attribute) -> Code;
    free_attribute = "EOS_Lobby_Attribute_Release"(*mut Attribute);
    free_details = "EOS_LobbyDetails_Release"(Ptr);
    send = "EOS_P2P_SendPacket"(Ptr, *const Send) -> Code;
    receive = "EOS_P2P_ReceivePacket"(Ptr, *const Receive, *mut User, *mut Socket, *mut u8, *mut u8, *mut u32) -> Code;
    accept = "EOS_P2P_AcceptConnection"(Ptr, *const Peer) -> Code;
    close = "EOS_P2P_CloseConnection"(Ptr, *const Peer) -> Code;
    on_request = "EOS_P2P_AddNotifyPeerConnectionRequest"(Ptr, *const Two<User, *const Socket>, Ptr, Asked) -> u64;
    voice = "EOS_Platform_GetRTCInterface"(Ptr) -> Ptr;
    audio = "EOS_RTC_GetAudioInterface"(Ptr) -> Ptr;
    voice_setting = "EOS_RTC_SetSetting"(Ptr, *const Two<Text, Text>) -> Code;
    voice_room = "EOS_Lobby_GetRTCRoomName"(Ptr, *const Two<Text, User>, *mut c_char, *mut u32) -> Code;
    voice_on = "EOS_Lobby_IsRTCRoomConnected"(Ptr, *const Two<Text, User>, *mut i32) -> Code;
    on_voice = "EOS_RTCAudio_AddNotifyAudioBeforeRender"(Ptr, *const BeforeRender, Ptr, Hear) -> u64;
    // The number of the notification has eight bytes.
    off_voice = "EOS_RTCAudio_RemoveNotifyAudioBeforeRender"(Ptr, u32, u32);
    say = "EOS_RTCAudio_SendAudio"(Ptr, *const SendVoice) -> Code;
}

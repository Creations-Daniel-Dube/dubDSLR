//! PTP and Canon EOS vendor opcodes / property codes.

pub const PTP_OC_OPEN_SESSION: u16 = 0x1002;
pub const PTP_OC_CLOSE_SESSION: u16 = 0x1003;
pub const PTP_OC_GET_OBJECT: u16 = 0x1009;
pub const PTP_OC_GET_OBJECT_INFO: u16 = 0x1008;
pub const PTP_OC_GET_THUMB: u16 = 0x100A;

pub const EOS_OC_GET_OBJECT: u16 = 0x9104;
pub const EOS_OC_GET_PARTIAL_OBJECT: u16 = 0x9107;
pub const EOS_OC_GET_THUMB_EX: u16 = 0x910A;
pub const EOS_OC_CAPTURE: u16 = 0x910F;
pub const EOS_OC_SET_DEVICE_PROP_VALUE: u16 = 0x9110;
pub const EOS_OC_SET_REMOTE_MODE: u16 = 0x9114;
pub const EOS_OC_SET_EVENT_MODE: u16 = 0x9115;
pub const EOS_OC_GET_EVENT: u16 = 0x9116;
pub const EOS_OC_TRANSFER_COMPLETE: u16 = 0x9117;
pub const EOS_OC_REMOTE_RELEASE_ON: u16 = 0x9128;
pub const EOS_OC_REMOTE_RELEASE_OFF: u16 = 0x9129;
pub const EOS_OC_INITIATE_VIEWFINDER: u16 = 0x9151;
pub const EOS_OC_TERMINATE_VIEWFINDER: u16 = 0x9152;
pub const EOS_OC_GET_VIEWFINDER_DATA: u16 = 0x9153;

pub const EOS_DPC_APERTURE: u32 = 0xD101;
pub const EOS_DPC_SHUTTER: u32 = 0xD102;
pub const EOS_DPC_ISO: u32 = 0xD103;
pub const EOS_DPC_CAPTURE_DEST: u32 = 0xD11C;
/// EvfOutputDevice: 0=off, 1=TFT, 2=PC, 3=TFT+PC.
pub const EOS_DPC_LIVE_VIEW: u32 = 0xD1B0;
/// EvfMode: 0=off, 1=on (needed on many mirrorless bodies).
pub const EOS_DPC_EVF_MODE: u32 = 0xD1B1;

pub const PTP_RC_OK: u16 = 0x2001;

pub const EOS_EVENT_OBJECT_ADDED: u32 = 0xC181;
/// PC/host transfer request (NOT 0xC18E — that is ShutdownTimerUpdated).
pub const EOS_EVENT_REQUEST_TRANSFER: u32 = 0xC186;
pub const EOS_EVENT_REQUEST_TRANSFER_DT: u32 = 0xC190;
pub const EOS_EVENT_REQUEST_TRANSFER_64: u32 = 0xC1A9;
pub const EOS_EVENT_OBJECT_ADDED_64: u32 = 0xC1A7;
pub const EOS_EVENT_PROP_CHANGED: u32 = 0xC189;
pub const EOS_EVENT_PROP_ALLOWED: u32 = 0xC18A;
pub const EOS_OC_KEEP_DEVICE_ON: u16 = 0x911D;

pub const LV_OUTPUT_NONE: u32 = 0;
pub const LV_OUTPUT_CAMERA: u32 = 1;
pub const LV_OUTPUT_HOST: u32 = 2;
pub const LV_OUTPUT_BOTH: u32 = 3;

pub const CAPTURE_DEST_CARD: u32 = 1;
pub const CAPTURE_DEST_HOST: u32 = 2;
pub const CAPTURE_DEST_BOTH: u32 = 3;

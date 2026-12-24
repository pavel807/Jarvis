use std::ffi::c_void;
use std::ptr;
use std::sync::{Arc, Mutex};

use block2::RcBlock;
use core_foundation::array::CFArray;
use core_foundation::base::TCFType;
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::string::CFString;
use objc2::msg_send;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{NSArray, NSNumber, NSString, NSUUID};

use super::pcm::{Buffer, FFT_SIZE, Ring};

type AudioObjectID = u32;
type OSStatus = i32;

#[repr(C)]
struct AudioObjectPropertyAddress {
    m_selector: u32,
    m_scope: u32,
    m_element: u32,
}

#[repr(C)]
struct AudioStreamBasicDescription {
    m_sample_rate: f64,
    m_format_id: u32,
    m_format_flags: u32,
    m_bytes_per_packet: u32,
    m_frames_per_packet: u32,
    m_bytes_per_frame: u32,
    m_channels_per_frame: u32,
    m_bits_per_channel: u32,
    m_reserved: u32,
}

#[repr(C)]
struct AudioBuffer {
    m_number_channels: u32,
    m_data_byte_size: u32,
    m_data: *mut c_void,
}

#[repr(C)]
struct AudioBufferList {
    m_number_buffers: u32,
    m_buffers: [AudioBuffer; 1],
}

const K_AUDIO_TAP_PROPERTY_FORMAT: u32 = 0x7466_6d74; // 'tfmt'
const K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL: u32 = 0x676c_6f62; // 'glob'

type CreateTap = unsafe extern "C" fn(*mut AnyObject, *mut AudioObjectID) -> OSStatus;
type DestroyTap = unsafe extern "C" fn(AudioObjectID) -> OSStatus;
// Keep older systems launchable even without the newer process tap symbols.
fn tap_functions() -> Option<(CreateTap, DestroyTap)> {
    // SAFETY: check both symbols before casting to their Core Audio ABI.
    unsafe {
        let create = libc::dlsym(
            libc::RTLD_DEFAULT,
            c"AudioHardwareCreateProcessTap".as_ptr(),
        );
        let destroy = libc::dlsym(
            libc::RTLD_DEFAULT,
            c"AudioHardwareDestroyProcessTap".as_ptr(),
        );
        if create.is_null() || destroy.is_null() {
            return None;
        }
        Some((
            std::mem::transmute::<*mut c_void, CreateTap>(create),
            std::mem::transmute::<*mut c_void, DestroyTap>(destroy),
        ))
    }
}
#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioHardwareCreateAggregateDevice(
        in_description: *const c_void,
        out_device_id: *mut AudioObjectID,
    ) -> OSStatus;
    fn AudioHardwareDestroyAggregateDevice(in_device_id: AudioObjectID) -> OSStatus;
    fn AudioObjectGetPropertyData(
        in_object_id: AudioObjectID,
        in_address: *const AudioObjectPropertyAddress,
        in_qualifier_data_size: u32,
        in_qualifier_data: *const c_void,
        io_data_size: *mut u32,
        out_data: *mut c_void,
    ) -> OSStatus;
    fn AudioDeviceCreateIOProcIDWithBlock(
        out_io_proc_id: *mut *mut c_void,
        in_device: AudioObjectID,
        in_dispatch_queue: *mut c_void,
        in_io_block: *mut c_void,
    ) -> OSStatus;
    fn AudioDeviceDestroyIOProcID(in_device: AudioObjectID, in_io_proc_id: *mut c_void)
    -> OSStatus;
    fn AudioDeviceStart(in_device: AudioObjectID, in_proc_id: *mut c_void) -> OSStatus;
    fn AudioDeviceStop(in_device: AudioObjectID, in_proc_id: *mut c_void) -> OSStatus;
}

pub struct AudioCapture {
    sample_rate: f64,
    ring: Arc<Mutex<Ring>>,
    _handles: Handles,
}

// Clean up even if a subsequent stage of initialization fails.
struct Handles {
    running: bool,
    destroy: DestroyTap,
    tap_id: AudioObjectID,
    device_id: AudioObjectID,
    io_proc: *mut c_void,
}

impl Drop for Handles {
    fn drop(&mut self) {
        // SAFETY: these handles are owned and registered together. Unregister IO first.
        unsafe {
            if self.running {
                AudioDeviceStop(self.device_id, self.io_proc);
            }
            if !self.io_proc.is_null() {
                AudioDeviceDestroyIOProcID(self.device_id, self.io_proc);
            }
            if self.device_id != 0 {
                AudioHardwareDestroyAggregateDevice(self.device_id);
            }
            (self.destroy)(self.tap_id);
        }
    }
}

impl AudioCapture {
    pub fn sample_rate(&self) -> f64 {
        self.sample_rate
    }

    pub fn take(&self) -> Option<([f32; FFT_SIZE], usize)> {
        self.ring.try_lock().ok()?.take()
    }

    pub fn start(processes: &[u32], muted: bool) -> Option<Self> {
        Self::open(processes, muted).ok()
    }

    fn open(processes: &[u32], muted: bool) -> Result<Self, ()> {
        let ring = Arc::new(Mutex::new(Ring::default()));
        let writer = ring.clone();
        let (create, destroy) = tap_functions().ok_or(())?;
        let Some(class) = AnyClass::get(c"CATapDescription") else {
            eprintln!("[spectrum] CATapDescription unavailable");
            return Err(());
        };

        // Never mute the global mix. MutedWhenTapped releases the
        // selected process as soon as the private tap stops.
        if muted && processes.is_empty() {
            return Err(());
        }
        let ids = processes
            .iter()
            .copied()
            .map(NSNumber::numberWithUnsignedInt)
            .collect::<Vec<_>>();
        let list = NSArray::from_retained_slice(&ids);
        let name = NSString::from_str("Island Spectrum");
        let uuid = NSUUID::UUID();
        let uuid_string = uuid.UUIDString().to_string();
        let mut tap_id: AudioObjectID = 0;
        // SAFETY: CATapDescription is checked above. These selectors
        // take NSNumber arrays, NSString, NSUUID, BOOL and NSInteger.
        // Retain the initialized object until create has copied it.
        let status = unsafe {
            let obj: *mut AnyObject = msg_send![class, alloc];
            let obj: *mut AnyObject = if processes.is_empty() {
                msg_send![obj, initStereoGlobalTapButExcludeProcesses: &*list]
            } else {
                msg_send![obj, initStereoMixdownOfProcesses: &*list]
            };
            if obj.is_null() {
                return Err(());
            }

            let _: () = msg_send![obj, setName: &*name];
            let _: () = msg_send![obj, setUUID: &*uuid];
            let _: () = msg_send![obj, setPrivate: true];
            if muted {
                let _: () = msg_send![obj, setMuteBehavior: 2_isize];
            }

            let status = create(obj, &mut tap_id);
            drop(objc2::rc::Retained::from_raw(obj));
            status
        };
        if status != 0 || tap_id == 0 {
            eprintln!("[spectrum] create process tap failed: {status}");
            return Err(());
        }

        let mut handles = Handles {
            destroy,
            tap_id,
            running: false,
            device_id: 0,
            io_proc: ptr::null_mut(),
        };
        let mut format = AudioStreamBasicDescription {
            m_sample_rate: 0.0,
            m_format_id: 0,
            m_format_flags: 0,
            m_bytes_per_packet: 0,
            m_frames_per_packet: 0,
            m_bytes_per_frame: 0,
            m_channels_per_frame: 0,
            m_bits_per_channel: 0,
            m_reserved: 0,
        };
        let address = AudioObjectPropertyAddress {
            m_selector: K_AUDIO_TAP_PROPERTY_FORMAT,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: 0,
        };
        let mut size = std::mem::size_of::<AudioStreamBasicDescription>() as u32;
        // SAFETY: tfmt returns a repr(C) ASBD. The in/out size matches its storage.
        let format_status = unsafe {
            AudioObjectGetPropertyData(
                tap_id,
                &address,
                0,
                ptr::null(),
                &mut size,
                &mut format as *mut _ as *mut c_void,
            )
        };
        // Only interpret native little-endian float32 linear PCM.
        if format_status != 0
            || size as usize != size_of::<AudioStreamBasicDescription>()
            || !format.m_sample_rate.is_finite()
            || format.m_sample_rate < 8000.0
            || format.m_format_id != u32::from_be_bytes(*b"lpcm")
            || format.m_bits_per_channel != 32
            || format.m_format_flags & 3 != 1
        {
            return Err(());
        }
        let sample_rate = format.m_sample_rate;
        let sub_tap = CFDictionary::from_CFType_pairs(&[
            (
                CFString::from_static_string("uid"),
                CFString::new(&uuid_string).as_CFType(),
            ),
            (
                CFString::from_static_string("drift"),
                CFBoolean::from(true).as_CFType(),
            ),
        ]);
        let tap_list = CFArray::from_CFTypes(&[sub_tap.as_CFType()]);
        let agg_name = format!(
            "Island Spectrum {}",
            &uuid_string[..8.min(uuid_string.len())]
        );
        let agg_uid = format!("island-spectrum-{uuid_string}");
        let description = CFDictionary::from_CFType_pairs(&[
            (
                CFString::from_static_string("name"),
                CFString::new(&agg_name).as_CFType(),
            ),
            (
                CFString::from_static_string("uid"),
                CFString::new(&agg_uid).as_CFType(),
            ),
            (
                CFString::from_static_string("private"),
                CFBoolean::from(true).as_CFType(),
            ),
            (
                CFString::from_static_string("stacked"),
                CFBoolean::from(false).as_CFType(),
            ),
            (
                CFString::from_static_string("tapautostart"),
                CFBoolean::from(true).as_CFType(),
            ),
            (CFString::from_static_string("taps"), tap_list.as_CFType()),
        ]);

        let mut device_id: AudioObjectID = 0;
        // SAFETY: description and device_id live through this synchronous call.
        let agg_status = unsafe {
            AudioHardwareCreateAggregateDevice(
                description.as_concrete_TypeRef() as *const c_void,
                &mut device_id,
            )
        };
        if agg_status != 0 || device_id == 0 {
            eprintln!("[spectrum] create aggregate device failed: {agg_status}");
            return Err(());
        }

        handles.device_id = device_id;
        let block = RcBlock::new(
            move |_now: *const c_void,
                  input_data: *const c_void,
                  _input_time: *const c_void,
                  _output_data: *mut c_void,
                  _output_time: *const c_void| {
                if input_data.is_null() {
                    return;
                }
                let list = input_data.cast::<AudioBufferList>();
                // SAFETY: the IO callback receives a live variable-length
                // AudioBufferList. Borrow the descriptors for this callback only.
                let buffers = unsafe {
                    let count = (*list).m_number_buffers as usize;
                    if !(1..=32).contains(&count) {
                        return;
                    }
                    std::slice::from_raw_parts(
                        (&raw const (*list).m_buffers).cast::<AudioBuffer>(),
                        count,
                    )
                };
                let mut views = [Buffer::default(); 32];
                for (dst, src) in views.iter_mut().zip(buffers) {
                    if src.m_data.is_null() || src.m_data_byte_size == 0 {
                        return;
                    }
                    // SAFETY: each input buffer provides this many readable bytes.
                    // Byte slices have no float alignment requirement and never escape.
                    dst.bytes = unsafe {
                        std::slice::from_raw_parts(
                            src.m_data.cast::<u8>(),
                            src.m_data_byte_size as usize,
                        )
                    };
                    dst.channels = src.m_number_channels as usize;
                }
                if let Ok(mut sink) = writer.try_lock() {
                    sink.push(&views[..buffers.len()]);
                }
            },
        );

        let mut io_proc: *mut c_void = ptr::null_mut();
        // SAFETY: the block has AudioDeviceIOBlock ABI. Core Audio
        // copies the block, which retains the ring until IO is unregistered.
        let proc_status = unsafe {
            AudioDeviceCreateIOProcIDWithBlock(
                &mut io_proc,
                device_id,
                ptr::null_mut(),
                RcBlock::as_ptr(&block) as *mut c_void,
            )
        };
        if proc_status != 0 || io_proc.is_null() {
            eprintln!("[spectrum] create IO proc failed: {proc_status}");
            return Err(());
        }

        handles.io_proc = io_proc;
        // SAFETY: io_proc is registered on this device.
        let start_status = unsafe { AudioDeviceStart(device_id, io_proc) };
        if start_status != 0 {
            eprintln!("[spectrum] start IO proc failed: {start_status}");
            return Err(());
        }

        handles.running = true;
        Ok(Self {
            ring,
            sample_rate,
            _handles: handles,
        })
    }
}

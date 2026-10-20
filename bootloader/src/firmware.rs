use bootloader::firmware_exit::{self, CallError, Firmware, Meta};
use uefi::{boot, Status};

#[repr(C, align(8))]
struct Buffer([u8; firmware_exit::MAP_BYTES]);

static mut MAP: Buffer = Buffer([0; firmware_exit::MAP_BYTES]);

pub struct FinalMap {
    pub meta: Meta,
    pub bytes: &'static [u8],
}

struct Services {
    get: unsafe extern "efiapi" fn(
        *mut usize,
        *mut boot::MemoryDescriptor,
        *mut usize,
        *mut usize,
        *mut u32,
    ) -> Status,
    exit: unsafe extern "efiapi" fn(*mut core::ffi::c_void, usize) -> Status,
    image: *mut core::ffi::c_void,
}

impl Firmware for Services {
    fn get_map(&mut self, buffer: &mut [u8]) -> Result<Meta, CallError> {
        let mut meta = Meta {
            map_size: buffer.len(),
            desc_size: 0,
            desc_version: 0,
            key: 0,
        };
        // SAFETY: firmware initialized these function pointers. MAP is aligned,
        // exclusively borrowed on the sole boot CPU, and the length passed is
        // its writable capacity. Firmware outputs remain scalars/bytes until
        // the shared decoder admits their bounds and version; no typed map
        // reference is formed. Only GetMemoryMap/ExitBootServices run here.
        let status = unsafe {
            (self.get)(
                &mut meta.map_size,
                buffer.as_mut_ptr().cast(),
                &mut meta.key,
                &mut meta.desc_size,
                &mut meta.desc_version,
            )
        };
        if status == Status::BUFFER_TOO_SMALL {
            Err(CallError::BufferTooSmall(meta.map_size))
        } else if status == Status::SUCCESS {
            Ok(meta)
        } else {
            Err(CallError::Firmware)
        }
    }

    fn exit(&mut self, key: usize) -> Result<(), CallError> {
        // SAFETY: key came from the immediately preceding validated map and
        // image is the live loader handle. Failure cannot unwind into protocol
        // cleanup; the bounded machine retries only the two permitted calls.
        let status = unsafe { (self.exit)(self.image, key) };
        if status == Status::SUCCESS {
            Ok(())
        } else if status == Status::INVALID_PARAMETER {
            Err(CallError::StaleKey)
        } else {
            Err(CallError::Firmware)
        }
    }
}

/// Caller has dropped all pool/protocol owners and retained all page owners.
/// Errors are terminal and must use direct serial/halt, never firmware services.
pub fn exit() -> Result<FinalMap, firmware_exit::Error> {
    // SAFETY: entry established the live system table. Copy only the two call
    // pointers before exit; never dereference boot services after success. This
    // function is called exactly once by the single-threaded loader, so MAP has
    // no other references. Its storage is retained LOADER_CODE/DATA, not heap.
    let (mut services, buffer) = unsafe {
        let system = uefi::table::system_table_raw().unwrap().as_ref();
        let table = &*system.boot_services;
        (
            Services {
                get: table.get_memory_map,
                exit: table.exit_boot_services,
                image: boot::image_handle().as_ptr(),
            },
            &mut (*core::ptr::addr_of_mut!(MAP)).0,
        )
    };
    let meta = firmware_exit::exit(&mut services, buffer)?;
    Ok(FinalMap {
        meta,
        bytes: &buffer[..meta.map_size],
    })
}

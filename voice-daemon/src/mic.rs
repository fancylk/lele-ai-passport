//! 系统级默认输入麦克风控制与动态热切换 (§六十八/§六十九).
//!   macOS: CoreAudio 原生 C API —— 推流时把系统默认输入切到目标虚拟麦克风,
//!          结束后还原, 进程退出/信号时无条件自愈.
//!   Windows: 未实现 (占位恒放行) —— 微信输入法的麦克风在设置里固定选
//!            CABLE Output, 无需动态切换.

#[cfg(target_os = "macos")]
mod imp {
use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Mutex;
    
    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    #[allow(non_snake_case)]
    pub struct AudioObjectPropertyAddress {
        pub mSelector: u32,
        pub mScope: u32,
        pub mElement: u32,
    }
    
    pub type AudioObjectID = u32;
    pub type AudioDeviceID = AudioObjectID;
    pub type OSStatus = i32;
    
    pub const K_AUDIO_OBJECT_SYSTEM_OBJECT: AudioObjectID = 1;
    pub const K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL: u32 = 0x676c6f62; // 'glob'
    pub const K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT: u32 = 0x696e7074;  // 'inpt'
    pub const K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN: u32 = 0;          // kAudioObjectPropertyElementMaster
    pub const K_AUDIO_HARDWARE_PROPERTY_DEFAULT_INPUT_DEVICE: u32 = 0x64496e20; // 'dIn '
    pub const K_AUDIO_HARDWARE_PROPERTY_DEVICES: u32 = 0x64657623;    // 'dev#'
    pub const K_AUDIO_OBJECT_PROPERTY_NAME: u32 = 0x6c6e616d;         // 'lnam' (kAudioDevicePropertyDeviceNameCFString)
    pub const K_AUDIO_DEVICE_PROPERTY_STREAMS: u32 = 0x73746d23;      // 'stm#'
    
    #[link(name = "CoreAudio", kind = "framework")]
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn AudioObjectGetPropertyData(
            inObjectID: AudioObjectID,
            inAddress: *const AudioObjectPropertyAddress,
            inQualifierDataSize: u32,
            inQualifierData: *const std::ffi::c_void,
            ioDataSize: *mut u32,
            outData: *mut std::ffi::c_void,
        ) -> OSStatus;
    
        fn AudioObjectGetPropertyDataSize(
            inObjectID: AudioObjectID,
            inAddress: *const AudioObjectPropertyAddress,
            inQualifierDataSize: u32,
            inQualifierData: *const std::ffi::c_void,
            outDataSize: *mut u32,
        ) -> OSStatus;
    
        fn AudioObjectSetPropertyData(
            inObjectID: AudioObjectID,
            inAddress: *const AudioObjectPropertyAddress,
            inQualifierDataSize: u32,
            inQualifierData: *const std::ffi::c_void,
            inDataSize: u32,
            inData: *const std::ffi::c_void,
        ) -> OSStatus;
    
        fn CFStringGetCString(
            theString: *const std::ffi::c_void,
            buffer: *mut libc::c_char,
            bufferSize: isize,
            encoding: u32,
        ) -> bool;
    
        fn CFRelease(cf: *const std::ffi::c_void);
    }
    
    /// 全局保存的原始麦克风 ID (0 表示未发生切换或已还原), 供退出信号处理函数直接还原
    static GLOBAL_SAVED_DEVICE_ID: AtomicU32 = AtomicU32::new(0);
    
    /// 获取当前系统默认输入设备 ID
    pub fn get_default_input_device() -> Option<AudioDeviceID> {
        let addr = AudioObjectPropertyAddress {
            mSelector: K_AUDIO_HARDWARE_PROPERTY_DEFAULT_INPUT_DEVICE,
            mScope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            mElement: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut id: AudioDeviceID = 0;
        let mut size = std::mem::size_of::<AudioDeviceID>() as u32;
        let status = unsafe {
            AudioObjectGetPropertyData(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &addr,
                0,
                std::ptr::null(),
                &mut size,
                &mut id as *mut _ as *mut std::ffi::c_void,
            )
        };
        if status == 0 {
            Some(id)
        } else {
            None
        }
    }
    
    /// 获取指定音频设备的显示名称
    pub fn get_device_name(id: AudioDeviceID) -> Option<String> {
        let addr = AudioObjectPropertyAddress {
            mSelector: K_AUDIO_OBJECT_PROPERTY_NAME,
            mScope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            mElement: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut cf_ptr: *const std::ffi::c_void = std::ptr::null();
        let mut size = std::mem::size_of::<*const std::ffi::c_void>() as u32;
        let status = unsafe {
            AudioObjectGetPropertyData(
                id,
                &addr,
                0,
                std::ptr::null(),
                &mut size,
                &mut cf_ptr as *mut _ as *mut std::ffi::c_void,
            )
        };
        if status != 0 || cf_ptr.is_null() {
            return None;
        }
        let mut buf = vec![0 as libc::c_char; 256];
        let ok = unsafe {
            CFStringGetCString(
                cf_ptr,
                buf.as_mut_ptr(),
                buf.len() as isize,
                0x08000100, // kCFStringEncodingUTF8
            )
        };
        unsafe { CFRelease(cf_ptr) };
        if ok {
            let u8_slice: &[u8] = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, buf.len()) };
            let len = u8_slice.iter().position(|&c| c == 0).unwrap_or(u8_slice.len());
            String::from_utf8(u8_slice[..len].to_vec()).ok()
        } else {
            None
        }
    }
    
    /// 设置系统默认输入设备 ID
    pub fn set_default_input_device(id: AudioDeviceID) -> bool {
        let addr = AudioObjectPropertyAddress {
            mSelector: K_AUDIO_HARDWARE_PROPERTY_DEFAULT_INPUT_DEVICE,
            mScope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            mElement: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let size = std::mem::size_of::<AudioDeviceID>() as u32;
        let status = unsafe {
            AudioObjectSetPropertyData(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &addr,
                0,
                std::ptr::null(),
                size,
                &id as *const _ as *const std::ffi::c_void,
            )
        };
        status == 0
    }
    
    /// 根据名称模糊查找具备输入流 (Input Stream) 的音频设备
    pub fn find_input_device_by_hint(hint: &str) -> Option<(AudioDeviceID, String)> {
        let addr = AudioObjectPropertyAddress {
            mSelector: K_AUDIO_HARDWARE_PROPERTY_DEVICES,
            mScope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            mElement: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut size = 0u32;
        if unsafe {
            AudioObjectGetPropertyDataSize(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &addr,
                0,
                std::ptr::null(),
                &mut size,
            )
        } != 0
        {
            return None;
        }
    
        let count = size as usize / std::mem::size_of::<AudioDeviceID>();
        let mut devices = vec![0 as AudioDeviceID; count];
        if unsafe {
            AudioObjectGetPropertyData(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &addr,
                0,
                std::ptr::null(),
                &mut size,
                devices.as_mut_ptr() as *mut _,
            )
        } != 0
        {
            return None;
        }
    
        for dev in devices {
            let stream_addr = AudioObjectPropertyAddress {
                mSelector: K_AUDIO_DEVICE_PROPERTY_STREAMS,
                mScope: K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT,
                mElement: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
            };
            let mut stm_size = 0u32;
            if unsafe { AudioObjectGetPropertyDataSize(dev, &stream_addr, 0, std::ptr::null(), &mut stm_size) } == 0
                && stm_size > 0
            {
                if let Some(name) = get_device_name(dev) {
                    if name.to_lowercase().contains(&hint.to_lowercase()) {
                        return Some((dev, name));
                    }
                }
            }
        }
        None
    }
    
    /// 进程退出安全恢复钩子 (可在 SIGINT / SIGTERM 信号或 atexit 中调用)
    pub fn cleanup_mic_on_exit() {
        let saved = GLOBAL_SAVED_DEVICE_ID.swap(0, Ordering::SeqCst);
        if saved != 0 {
            if set_default_input_device(saved) {
                let name = get_device_name(saved).unwrap_or_else(|| "ID".into());
                eprintln!("[audio] 进程退出, 已紧急自愈还原系统默认麦克风: {name}");
            }
        }
    }
    
    /// §七十补: 判断名称是否虚拟设备 (占住"跟随系统默认"语义的 Only 允许占用者)
    fn is_virtual_name(name: &str) -> bool {
        name.to_lowercase().contains("blackhole")
    }

    /// §七十补 自愈: 非推流状态下, 若系统默认输入卡在虚拟设备 (上次进程被 SIGKILL/
    /// 崩溃导致 switch-restore 失配, 或被手动误设), 自动切回第一个真实麦克风.
    /// 推流期间 (trigger 持有切麦) 不动. 返回是否执行了自愈.
    pub const MIC_HEAL_EVERY: std::time::Duration = std::time::Duration::from_secs(4);

    pub fn heal_stuck_virtual_default() -> bool {
        let Some(cur_id) = get_default_input_device() else { return false };
        let Some(cur_name) = get_device_name(cur_id) else { return false };
        if !is_virtual_name(&cur_name) {
            return false;
        }
        if let Some((real_id, real_name)) = find_first_real_input() {
            if set_default_input_device(real_id) {
                crate::logi!("[audio] 自愈: 默认输入卡在虚拟设备 ({}), 已还原真实麦克风 {}",
                             cur_name, real_name);
                return true;
            }
        }
        false
    }

    /// §七十补: 找第一个非虚拟的真实输入设备 (优先内置 MacBook Pro 麦克风).
    /// 枚举必须走 kAudioHardwarePropertyDevices (设备 ID 非顺序编号, 不能 1..64 遍历!)
    pub fn find_first_real_input() -> Option<(AudioDeviceID, String)> {
        let addr = AudioObjectPropertyAddress {
            mSelector: K_AUDIO_HARDWARE_PROPERTY_DEVICES,
            mScope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            mElement: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut size = 0u32;
        if unsafe {
            AudioObjectGetPropertyDataSize(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &addr,
                0,
                std::ptr::null(),
                &mut size,
            )
        } != 0
        {
            return None;
        }
        let count = size as usize / std::mem::size_of::<AudioDeviceID>();
        let mut devices = vec![0 as AudioDeviceID; count];
        if unsafe {
            AudioObjectGetPropertyData(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &addr,
                0,
                std::ptr::null(),
                &mut size,
                devices.as_mut_ptr() as *mut _,
            )
        } != 0
        {
            return None;
        }

        let mut fallback = None;
        for dev in devices {
            let Some(name) = get_device_name(dev) else { continue };
            let lower = name.to_lowercase();
            // 排除虚拟/非物理收音设备
            if lower.contains("blackhole") || lower.contains("transcriptions") {
                continue;
            }
            let stream_addr = AudioObjectPropertyAddress {
                mSelector: K_AUDIO_DEVICE_PROPERTY_STREAMS,
                mScope: K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT,
                mElement: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
            };
            let mut stm_size = 0u32;
            if unsafe { AudioObjectGetPropertyDataSize(dev, &stream_addr, 0, std::ptr::null(), &mut stm_size) } != 0
                || stm_size == 0
            {
                continue; // 无输入流
            }
            let entry = (dev, name.clone());
            if lower.contains("macbook") {
                return Some(entry); // 内置麦优先
            }
            if fallback.is_none() {
                fallback = Some(entry);
            }
        }
        fallback
    }

    /// 麦克风按需动态热切换器
    pub struct MicSwitcher {
        saved_device: Mutex<Option<(AudioDeviceID, String)>>,
        enabled: bool,
    }
    
    impl MicSwitcher {
        pub fn new(enabled: bool) -> Self {
            Self {
                saved_device: Mutex::new(None),
                enabled,
            }
        }
    
        /// 切换到目标虚拟麦克风 (如 "BlackHole 2ch")
        pub fn switch_to_target(&self, target_hint: &str) -> bool {
            if !self.enabled {
                return false;
            }
    
            let mut saved_lock = self.saved_device.lock().unwrap();
            if saved_lock.is_some() {
                // 已处于切麦状态, 保持当前切麦状态 (幂等保证)
                return true;
            }
    
            // §七十补: 切换前若默认输入卡在虚拟设备 (上次异常残留), 先自愈到真实麦,
            // 保证 pre-device 是真实麦克风 → 推流结束能正确还原, 不再卡死
            heal_stuck_virtual_default();

            let Some(current_id) = get_default_input_device() else {
                crate::logi!("[audio] 获取当前系统默认麦克风失败, 跳过切换");
                return false;
            };
            let current_name = get_device_name(current_id).unwrap_or_else(|| format!("ID:{current_id}"));
    
            let Some((target_id, target_name)) = find_input_device_by_hint(target_hint) else {
                crate::logi!("[audio] 未在系统输入设备中找到 {:?}, 跳过动态切麦", target_hint);
                return false;
            };
    
            // 如果当前默认输入设备已经等于目标设备，无需切换也无需暂存
            if current_id == target_id {
                crate::logi!("[audio] 当前默认麦克风已为目标设备 ({target_name}), 无需切换");
                return true;
            }
    
            crate::logi!(
                "[audio] 🎙 动态切换系统默认麦克风: {} -> {}",
                current_name,
                target_name
            );
    
            if set_default_input_device(target_id) {
                GLOBAL_SAVED_DEVICE_ID.store(current_id, Ordering::SeqCst);
                *saved_lock = Some((current_id, current_name));
                true
            } else {
                crate::logi!("[audio] 切换默认输入设备至 {} 失败", target_name);
                false
            }
        }
    
        /// 还原回原始系统默认麦克风
        pub fn restore(&self) -> bool {
            if !self.enabled {
                return false;
            }
    
            let mut saved_lock = self.saved_device.lock().unwrap();
            if let Some((orig_id, orig_name)) = saved_lock.take() {
                GLOBAL_SAVED_DEVICE_ID.store(0, Ordering::SeqCst);
                crate::logi!("[audio] 🎙 恢复系统默认麦克风 -> {}", orig_name);
                set_default_input_device(orig_id)
            } else {
                true
            }
        }
    }
    
    impl Drop for MicSwitcher {
        fn drop(&mut self) {
            self.restore();
        }
    }
    
    #[cfg(test)]
    mod tests {
        use super::*;
    
        #[test]
        fn test_get_default_input() {
            if let Some(id) = get_default_input_device() {
                let name = get_device_name(id);
                println!("Default input: id={id}, name={name:?}");
                assert!(id > 0);
                assert!(name.is_some());
            }
        }
    
        #[test]
        fn test_mic_switcher_idempotent() {
            let switcher = MicSwitcher::new(true);
            // 如果系统有 BlackHole，测试切换与恢复；若无 BlackHole 则平稳返回
            if let Some((_, bh_name)) = find_input_device_by_hint("BlackHole") {
                let orig_id = get_default_input_device().unwrap();
                let switched = switcher.switch_to_target(&bh_name);
                assert!(switched);
    
                // 重复调用 switch_to_target 保证幂等，不覆盖原始设备
                switcher.switch_to_target(&bh_name);
    
                // 还原
                let restored = switcher.restore();
                assert!(restored);
                let final_id = get_default_input_device().unwrap();
                assert_eq!(orig_id, final_id);
            }
        }
    }
    
}

#[cfg(not(target_os = "macos"))]
mod imp {
    //! Windows: IMMDeviceEnumerator 枚举 + 未公开 IPolicyConfig::SetDefaultEndpoint
    //! (vtable[13]) 热切系统默认输入, 三个 role 全切 —— 移植自
    //! tools/voice_receiver.py WinDefaultMicSwitcher (2026-10-21 实测有效, WeType 跟随系统默认麦).
    //! 纯 FFI 零依赖, COM 失败仅记日志并降级, 不影响收流.

    use std::sync::Mutex;

    type Com = *mut core::ffi::c_void;
    type HRESULT = i32;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        d1: u32,
        d2: u16,
        d3: u16,
        d4: [u8; 8],
    }

    const CLSID_MMDEVICE_ENUMERATOR: Guid = Guid { d1: 0xBCDE0395, d2: 0xE52F, d3: 0x467C, d4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E] };
    const IID_IMMDEVICE_ENUMERATOR: Guid = Guid { d1: 0xA95664D2, d2: 0x9614, d3: 0x4F35, d4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6] };
    const CLSID_POLICY_CONFIG_CLIENT: Guid = Guid { d1: 0x870AF99C, d2: 0x171D, d3: 0x4F9E, d4: [0xAF, 0x0D, 0xE6, 0x3D, 0xF4, 0x0C, 0x2B, 0xC9] };
    const IID_IPOLICY_CONFIG: Guid = Guid { d1: 0xF8679F50, d2: 0x850A, d3: 0x41CF, d4: [0x9C, 0x72, 0x43, 0x0F, 0x29, 0x02, 0x90, 0xC8] };
    // PKEY_Device_FriendlyName = {a45c254e-df1c-4efd-8020-67d146a850e0}, pid 14
    const PKEY_DEVICE_FRIENDLYNAME: Guid = Guid { d1: 0xA45C254E, d2: 0xDF1C, d3: 0x4EFD, d4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0] };

    #[repr(C)]
    struct PropKey {
        fmtid: Guid,
        pid: u32,
    }

    #[repr(C)]
    struct PropVariant {
        vt: u16,
        r1: u16,
        r2: u16,
        r3: u16,
        pwsz: *const u16,
    }

    extern "system" {
        fn CoInitializeEx(reserved: Com, mode: u32) -> HRESULT;
        fn CoCreateInstance(clsid: *const Guid, outer: Com, clsctx: u32, iid: *const Guid, out: *mut Com) -> HRESULT;
        fn CoTaskMemFree(p: Com);
        fn PropVariantClear(pv: *mut PropVariant) -> HRESULT;
    }

    const COINIT_APARTMENTTHREADED: u32 = 2;
    const CLSCTX_INPROC_SERVER: u32 = 1;
    // vtable 槽位 (与 Python 版逐位对齐, 实测口径): IMMDeviceEnumerator
    // [3]=EnumAudioEndpoints [4]=GetDefaultAudioEndpoint; IMMDevice
    // [4]=OpenPropertyStore [5]=GetId; IPropertyStore [5]=GetValue;
    // IMMDeviceCollection [3]=GetCount [4]=Item; IPolicyConfig [13]=SetDefaultEndpoint.
    const VT_ENUM_ENUMENDPOINTS: usize = 3;
    const VT_ENUM_GETDEFAULT: usize = 4;
    const VT_DEV_OPENSTORE: usize = 4;
    const VT_DEV_GETID: usize = 5;
    const VT_STORE_GETVALUE: usize = 5;
    const VT_COLL_GETCOUNT: usize = 3;
    const VT_COLL_ITEM: usize = 4;
    const VT_OBJ_RELEASE: usize = 2;
    const VT_POLICY_SETDEFAULT: usize = 13;

    const E_CAPTURE: i32 = 1; // dataflow: eCapture
    const E_CONSOLE: i32 = 0; // role: eConsole
    const DEVICE_STATE_ACTIVE: u32 = 1;
    const STGM_READ: i32 = 0;

    unsafe fn call0(o: Com, i: usize) -> HRESULT {
        // 对象首槽是 vtable 指针, 先解引用再按槽位取函数指针 (少一次解引用 = 调对象数据 = AV)
        let vtbl = *(o as *mut *mut Com);
        let f: extern "system" fn(Com) -> HRESULT = core::mem::transmute(vtbl.add(i).read());
        f(o)
    }
    unsafe fn call1<A1>(o: Com, i: usize, a1: A1) -> HRESULT {
        // 对象首槽是 vtable 指针, 先解引用再按槽位取函数指针 (少一次解引用 = 调对象数据 = AV)
        let vtbl = *(o as *mut *mut Com);
        let f: extern "system" fn(Com, A1) -> HRESULT = core::mem::transmute(vtbl.add(i).read());
        f(o, a1)
    }
    unsafe fn call2<A1, A2>(o: Com, i: usize, a1: A1, a2: A2) -> HRESULT {
        // 对象首槽是 vtable 指针, 先解引用再按槽位取函数指针 (少一次解引用 = 调对象数据 = AV)
        let vtbl = *(o as *mut *mut Com);
        let f: extern "system" fn(Com, A1, A2) -> HRESULT = core::mem::transmute(vtbl.add(i).read());
        f(o, a1, a2)
    }
    unsafe fn call3<A1, A2, A3>(o: Com, i: usize, a1: A1, a2: A2, a3: A3) -> HRESULT {
        // 对象首槽是 vtable 指针, 先解引用再按槽位取函数指针 (少一次解引用 = 调对象数据 = AV)
        let vtbl = *(o as *mut *mut Com);
        let f: extern "system" fn(Com, A1, A2, A3) -> HRESULT = core::mem::transmute(vtbl.add(i).read());
        f(o, a1, a2, a3)
    }

    /// COM 对象 RAII: 析构 Release (vtable[2])
    struct ComObj(Com);
    impl ComObj {
        fn get(&self) -> Com {
            self.0
        }
    }
    impl Drop for ComObj {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = call0(self.0, VT_OBJ_RELEASE);
                }
            }
        }
    }

    fn ensure_com() {
        unsafe {
            // S_FALSE / RPC_E_CHANGED_MODE 都继续 —— 该线程已初始化过即可用
            let _ = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
        }
    }

    fn co_create(clsid: &Guid, iid: &Guid) -> Option<ComObj> {
        unsafe {
            let mut out: Com = std::ptr::null_mut();
            if CoCreateInstance(clsid, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, iid, &mut out) == 0 {
                Some(ComObj(out))
            } else {
                None
            }
        }
    }

    fn read_wide(p: *const u16) -> String {
        let mut v = Vec::new();
        let mut i = 0usize;
        unsafe {
            loop {
                let c = *p.add(i);
                if c == 0 {
                    break;
                }
                v.push(c);
                i += 1;
            }
        }
        String::from_utf16_lossy(&v)
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// (endpoint id, friendly name)
    fn device_info(dev: Com) -> Option<(String, String)> {
        unsafe {
            let mut store: Com = std::ptr::null_mut();
            if call2(dev, VT_DEV_OPENSTORE, STGM_READ, &mut store) != 0 || store.is_null() {
                return None;
            }
            let store = ComObj(store);
            let mut pv = PropVariant { vt: 0, r1: 0, r2: 0, r3: 0, pwsz: std::ptr::null() };
            let key = PropKey { fmtid: PKEY_DEVICE_FRIENDLYNAME, pid: 14 };
            if call2(store.get(), VT_STORE_GETVALUE, &key, &mut pv) != 0 {
                return None;
            }
            let name = if pv.pwsz.is_null() { "?".into() } else { read_wide(pv.pwsz) };
            let _ = PropVariantClear(&mut pv);
            let mut idp: *const u16 = std::ptr::null();
            if call1(dev, VT_DEV_GETID, &mut idp) != 0 || idp.is_null() {
                return None;
            }
            let id = read_wide(idp);
            CoTaskMemFree(idp as Com);
            Some((id, name))
        }
    }

    fn enum_capture() -> Option<Vec<(String, String)>> {
        ensure_com();
        let enumr = co_create(&CLSID_MMDEVICE_ENUMERATOR, &IID_IMMDEVICE_ENUMERATOR)?;
        let mut coll: Com = std::ptr::null_mut();
        unsafe {
            if call3(enumr.get(), VT_ENUM_ENUMENDPOINTS, E_CAPTURE, DEVICE_STATE_ACTIVE, &mut coll) != 0
                || coll.is_null()
            {
                return None;
            }
        }
        let coll = ComObj(coll);
        let mut n: u32 = 0;
        unsafe {
            if call1(coll.get(), VT_COLL_GETCOUNT, &mut n) != 0 {
                return None;
            }
        }
        let mut out = Vec::new();
        for i in 0..n {
            unsafe {
                let mut dev: Com = std::ptr::null_mut();
                if call2(coll.get(), VT_COLL_ITEM, i, &mut dev) == 0 && !dev.is_null() {
                    let d = ComObj(dev);
                    if let Some(info) = device_info(d.get()) {
                        out.push(info);
                    }
                }
            }
        }
        Some(out)
    }

    pub(crate) fn default_capture() -> Option<(String, String)> {
        ensure_com();
        let enumr = co_create(&CLSID_MMDEVICE_ENUMERATOR, &IID_IMMDEVICE_ENUMERATOR)?;
        let mut dev: Com = std::ptr::null_mut();
        unsafe {
                if call3(enumr.get(), VT_ENUM_GETDEFAULT, E_CAPTURE, E_CONSOLE, &mut dev) != 0
                || dev.is_null()
            {
                return None;
            }
        }
        let dev = ComObj(dev);
        device_info(dev.get())
    }

    /// IPolicyConfig::SetDefaultEndpoint, 三个 role 全切 (Python 同款)
    fn set_default_endpoint(id: &str) -> Result<(), String> {
        ensure_com();
        let pc = co_create(&CLSID_POLICY_CONFIG_CLIENT, &IID_IPOLICY_CONFIG)
            .ok_or("CPolicyConfigClient 创建失败")?;
        let wide = to_wide(id);
        for role in 0..=2i32 {
            let hr = unsafe { call2(pc.get(), VT_POLICY_SETDEFAULT, wide.as_ptr(), role) };
            if hr != 0 {
                return Err(format!("SetDefaultEndpoint role={role} hr={hr:#x}"));
            }
        }
        Ok(())
    }

    /// VB-Cable 两侧名字不同: 播放端 "CABLE Input" / 录音端 "CABLE Output".
    /// 配置里的 target 是播放端名 (与 Mac "BlackHole 2ch" 同名不同侧), 切麦时先
    /// 原名匹配, 再试 Input→Output 对位.
    fn candidate_hints(hint: &str) -> Vec<String> {
        let mut v = vec![hint.to_string()];
        let swapped = hint.replace("Input", "Output");
        if swapped != hint {
            v.push(swapped);
        }
        v
    }

    fn is_virtual_name(name: &str) -> bool {
        let n = name.to_lowercase();
        n.contains("cable") || n.contains("virtual")
    }

    /// 进程退出安全恢复钩子 (信号/atexit 路径; Arc Drop 之外的兜底)
    static GLOBAL_SAVED: Mutex<Option<String>> = Mutex::new(None);

    /// 麦克风按需动态热切换器
    pub struct MicSwitcher {
        saved: Mutex<Option<(String, String)>>, // (endpoint id, name)
        enabled: bool,
    }

    impl MicSwitcher {
        pub fn new(enabled: bool) -> Self {
            Self { saved: Mutex::new(None), enabled }
        }

        /// 切换到目标虚拟麦克风录音端 (如 "CABLE Output")
        pub fn switch_to_target(&self, target_hint: &str) -> bool {
            if !self.enabled {
                return false;
            }
            let mut saved = self.saved.lock().unwrap();
            if saved.is_some() {
                return true; // 已处于切麦状态, 幂等
            }
            let Some(devs) = enum_capture() else {
                crate::logi!("[mic] 枚举录音端点失败, 跳过切麦");
                return false;
            };
            let hints = candidate_hints(target_hint);
            let target = devs.iter().find(|(_, name)| {
                hints.iter().any(|h| name.to_lowercase().contains(&h.to_lowercase()))
            });
            let Some((tid, tname)) = target else {
                crate::logi!("[mic] 未找到目标麦克风 '{}' (候选 {:?}), 跳过切麦", target_hint, hints);
                return false;
            };
            let cur = default_capture();
            if cur.as_ref().map(|(id, _)| id == tid).unwrap_or(false) {
                return true; // 已是目标设备, 不切不暂存
            }
            if let Err(e) = set_default_endpoint(tid) {
                crate::logi!("[mic] 切换默认麦克风失败(忽略, 继续收流): {e}");
                return false;
            }
            crate::logi!(
                "[mic] 🎙 动态切换系统默认麦克风: {} -> {}",
                cur.as_ref().map(|(_, n)| n.as_str()).unwrap_or("?"),
                tname
            );
            match cur {
                Some((id, name)) => {
                    *saved = Some((id.clone(), name));
                    *GLOBAL_SAVED.lock().unwrap() = Some(id);
                }
                None => {
                    *saved = Some((String::new(), "无默认设备".into()));
                }
            }
            true
        }

        pub fn restore(&self) {
            let saved = { self.saved.lock().unwrap().take() };
            restore_saved(saved);
        }
    }

    fn restore_saved(saved: Option<(String, String)>) {
        let Some((id, name)) = saved else { return };
        if id.is_empty() {
            return;
        }
        match set_default_endpoint(&id) {
            Ok(()) => {
                crate::logi!("[mic] 🎙 恢复系统默认麦克风 -> {name}");
                *GLOBAL_SAVED.lock().unwrap() = None;
            }
            Err(e) => crate::logi!("[mic] 恢复默认麦克风失败: {e}"),
        }
    }

    impl Drop for MicSwitcher {
        fn drop(&mut self) {
            self.restore();
        }
    }

    pub fn cleanup_mic_on_exit() {
        let Some(id) = GLOBAL_SAVED.lock().unwrap().take() else { return };
        if id.is_empty() {
            return;
        }
        match set_default_endpoint(&id) {
            Ok(()) => crate::logi!("[mic] 进程退出, 已紧急自愈还原系统默认麦克风"),
            Err(e) => crate::logi!("[mic] 退出还原默认麦克风失败: {e}"),
        }
    }

    /// §七十补对位 自愈: 非推流状态下默认输入卡在 VB-Cable (上次进程被强杀导致
    /// switch-restore 失配, 或被手动误设) → 自动切回第一个真实麦克风.
    pub const MIC_HEAL_EVERY: std::time::Duration = std::time::Duration::from_secs(4);

    pub fn heal_stuck_virtual_default() -> bool {
        let Some((cur_id, cur_name)) = default_capture() else { return false };
        if !is_virtual_name(&cur_name) {
            return false;
        }
        let Some(devs) = enum_capture() else { return false };
        // 优先名字带"麦克风/microphone"的真实设备, 退而求第一个非虚拟
        let real = devs
            .iter()
            .filter(|(_, name)| !is_virtual_name(name))
            .find(|(_, name)| {
                let n = name.to_lowercase();
                n.contains("麦克风") || n.contains("microphone") || n.contains("mic")
            })
            .or_else(|| devs.iter().find(|(_, name)| !is_virtual_name(name)));
        let Some((rid, rname)) = real else { return false };
        match set_default_endpoint(rid) {
            Ok(()) => {
                crate::logi!("[mic] 自愈: 默认输入卡在虚拟设备 ({}), 已还原真实麦克风 {}", cur_name, rname);
                true
            }
            Err(_) => false,
        }
    }

    /// doctor 用: Windows 端暂无默认输入设备枚举
    pub fn get_default_input_device() -> Option<u32> {
        None
    }
    pub fn get_device_name(_id: u32) -> Option<String> {
        None
    }
    pub fn find_input_device_by_hint(_hint: &str) -> Option<(u32, String)> {
        None
    }
}

pub use imp::cleanup_mic_on_exit;
pub use imp::heal_stuck_virtual_default;
pub use imp::MIC_HEAL_EVERY;
pub use imp::get_default_input_device;
pub use imp::get_device_name;
pub use imp::find_input_device_by_hint;
pub use imp::MicSwitcher;

#[cfg(all(test, not(target_os = "macos")))]
mod win_tests {
    /// 真机往返测试: 切默认麦到 CABLE Output → 验证 → 还原 (改动系统默认输入, 秒级)
    #[test]
    fn test_switch_roundtrip() {
        let before = super::imp::default_capture().expect("应能读到默认输入设备");
        println!("before: {:?}", before);
        assert!(!before.1.to_lowercase().contains("cable"), "测试前提: 默认输入不是 CABLE");
        let s = super::imp::MicSwitcher::new(true);
        // hint 是播放端名 "CABLE Input", 应自动对位录音端 "CABLE Output"
        assert!(s.switch_to_target("CABLE Input"), "switch_to_target 应成功");
        let during = super::imp::default_capture().expect("切换后应能读到默认输入");
        println!("during: {:?}", during);
        assert!(during.1.to_lowercase().contains("cable"), "推流期默认输入应为 CABLE, 实际 {:?}", during.1);
        s.restore();
        let after = super::imp::default_capture().expect("还原后应能读到默认输入");
        println!("after: {:?}", after);
        assert!(!after.1.to_lowercase().contains("cable"), "还原后默认输入不应是 CABLE");
    }
}

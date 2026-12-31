use sat_core::error::{Error, Result};
use sat_core::tuner::AdapterInfo;
use windows::core::{w, BSTR, GUID, VARIANT};
use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE};
use windows::Win32::Media::{DirectShow::ICreateDevEnum, MediaFoundation::CLSID_SystemDeviceEnum};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, StructuredStorage::IPropertyBag,
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

const BDA_NETWORK_TUNER_CATEGORY: GUID = GUID::from_u128(0x71985f48_1ca1_11d3_9cc8_00c04f7971e0);

struct ComApartment(bool);

impl ComApartment {
    fn enter() -> windows::core::Result<Self> {
        // COM initialization and cleanup both run on the calling thread.
        let status = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if status == RPC_E_CHANGED_MODE {
            // The thread already owns an apartment of a different type.
            return Ok(Self(false));
        }
        status.ok()?;
        Ok(Self(true))
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

pub(super) fn enumerate() -> Result<Vec<AdapterInfo>> {
    enumerate_com().map_err(|error| {
        Error::Tuner(format!(
            "Windows konnte die BDA-Tuner nicht auflisten: {error}"
        ))
    })
}

fn enumerate_com() -> windows::core::Result<Vec<AdapterInfo>> {
    let _apartment = ComApartment::enter()?;
    // The apartment outlives each interface. The generated bindings own
    // references to the monikers and property bags returned by DirectShow.
    unsafe {
        let enumerator: ICreateDevEnum =
            CoCreateInstance(&CLSID_SystemDeviceEnum, None, CLSCTX_INPROC_SERVER)?;
        let mut monikers = None;
        enumerator.CreateClassEnumerator(&BDA_NETWORK_TUNER_CATEGORY, &mut monikers, 0)?;
        let Some(monikers) = monikers else {
            return Ok(Vec::new());
        };

        let mut adapters = Vec::new();
        loop {
            let mut item = [None];
            let status = monikers.Next(&mut item, None);
            if status == S_FALSE {
                break;
            }
            status.ok()?;
            let [Some(moniker)] = item else { break };
            let index = adapters.len() as u32;
            let name = (|| {
                let properties: IPropertyBag = moniker.BindToStorage(None, None).ok()?;
                let mut value = VARIANT::default();
                properties.Read(w!("FriendlyName"), &mut value, None).ok()?;
                let name = BSTR::try_from(&value).ok()?.to_string();
                (!name.trim().is_empty()).then_some(name)
            })()
            .unwrap_or_else(|| format!("BDA-Tuner {}", index + 1));
            adapters.push(AdapterInfo {
                index,
                name,
                frontend_count: 0,
                demux_count: 0,
                dvr_count: 0,
                ca_slot_count: 0,
            });
        }
        Ok(adapters)
    }
}

use crate::style::{self, Palette};
use droidpilot_device::AdbDevice;
use gpui::{prelude::*, *};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
};

fn compact(serial: &str) -> String {
    if let Some(number) = serial.strip_prefix("emulator-")
        && !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit())
    {
        return number.into();
    }
    if let Ok(address) = serial.parse::<SocketAddr>() {
        let host = match address.ip() {
            IpAddr::V4(ip) => {
                let [_, _, c, d] = ip.octets();
                format!("…{c}.{d}")
            }
            IpAddr::V6(ip) => {
                let parts = ip.segments();
                format!("[…{:x}:{:x}]", parts[6], parts[7])
            }
        };
        return format!("{host}:{}", address.port());
    }
    let name = serial.trim_end_matches('.');
    let name = name.strip_suffix("._adb-tls-connect._tcp").unwrap_or(name);
    if let Some((start, _)) = name.char_indices().nth_back(8)
        && start > 0
    {
        format!("…{}", &name[start..])
    } else {
        name.to_owned()
    }
}

pub fn labels(devices: &[AdbDevice]) -> HashMap<&str, String> {
    let mut groups = HashMap::<String, Vec<&str>>::new();
    for device in devices {
        groups
            .entry(compact(&device.serial))
            .or_default()
            .push(&device.serial);
    }
    let mut labels = HashMap::with_capacity(devices.len());
    for (label, mut serials) in groups {
        if let [serial] = serials.as_slice() {
            labels.insert(*serial, label);
        } else {
            serials.sort_unstable();
            for (index, serial) in serials.into_iter().enumerate() {
                labels.insert(serial, format!("#{} · {label}", index + 1));
            }
        }
    }
    labels
}

pub fn serial_label(serial: &str, label: &str, theme: Palette) -> Stateful<Div> {
    let full = SharedString::from(serial.to_owned());
    div()
        .id(SharedString::from(format!("device-id-{serial}")))
        .aria_label(full.clone())
        .tooltip(move |_, cx| style::hint(full.clone(), None, cx))
        .flex_none()
        .whitespace_nowrap()
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(11.))
        .text_color(rgb(theme.ink))
        .child(label.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{AdbDevice, HashMap, labels};
    #[test]
    fn same_model_and_shared_suffixes_remain_distinguishable_in_any_scan_order() {
        let mut devices = [
            "emulator-5654",
            "emulator-5656",
            "10.0.1.25:5555",
            "10.0.1.26:5555",
            "172.16.1.25:5555",
            "USB-A-0123456789",
            "USB-B-0123456789",
            "adb-unit-abc45._adb-tls-connect._tcp.",
            "[fe80::1]:5555",
        ]
        .map(|serial| AdbDevice {
            serial: serial.into(),
            model: Some("Pixel".into()),
            status: "device".into(),
            usb: false,
        });
        let expected = labels(&devices)
            .into_iter()
            .map(|(id, label)| (id.to_owned(), label))
            .collect::<HashMap<_, _>>();
        assert_eq!(
            expected
                .values()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            devices.len()
        );
        assert_eq!(expected["emulator-5654"], "5654");
        assert_eq!(expected["10.0.1.26:5555"], "…1.26:5555");
        assert_eq!(
            expected["adb-unit-abc45._adb-tls-connect._tcp."],
            "…nit-abc45"
        );
        devices.reverse();
        for (id, label) in labels(&devices) {
            assert_eq!(expected[id], label);
        }
    }
}

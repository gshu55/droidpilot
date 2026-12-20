use crate::{adb_command, adb_failure_message};
use std::{
    process::Stdio,
    thread,
    time::{Duration, Instant},
};

pub const PHYSICAL_SHAKE_HINT: &str = "此连接没有模拟加速度接口，请轻摇实体设备。";

pub fn supports_shake(serial: &str) -> bool {
    serial
        .strip_prefix("emulator-")
        .is_some_and(|port| port.parse::<u16>().is_ok())
}

fn console(serial: &str, args: &[&str]) -> Result<String, String> {
    let mut command = vec!["-s", serial, "emu", "sensor"];
    command.extend_from_slice(args);
    // adb emu uses a local console socket. Bound the wait so a disappearing emulator cannot hang application exit.
    let mut child = adb_command()
        .args(command)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(2);
    while child.try_wait().map_err(|e| e.to_string())?.is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("模拟器加速度指令超时".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&output.stdout);
    // The emulator console can reply KO or close without OK while adb still exits successfully.
    if !output.status.success()
        || text.lines().any(|line| line.trim_start().starts_with("KO"))
        || text.lines().next_back().map(str::trim) != Some("OK")
    {
        return Err(adb_failure_message(&output, "模拟器未确认加速度指令"));
    }
    Ok(text.into_owned())
}

fn acceleration(reply: &str) -> Result<[f32; 3], String> {
    let invalid = || "无法读取模拟器的三轴加速度".to_string();
    let value = reply
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.trim() == "acceleration").then_some(value.trim())
        })
        .ok_or_else(invalid)?;
    let mut fields = value.split(':');
    let mut xyz = [0.; 3];
    for v in &mut xyz {
        *v = fields
            .next()
            .and_then(|n| n.trim().parse::<f32>().ok())
            .filter(|n| n.is_finite())
            .ok_or_else(invalid)?;
    }
    if fields.next().is_some() {
        return Err(invalid());
    }
    Ok(xyz)
}

/// Sends a short lateral acceleration gesture, then restores the emulator's original posture.
pub fn shake(serial: &str) -> Result<(), String> {
    if !supports_shake(serial) {
        return Err(PHYSICAL_SHAKE_HINT.into());
    }
    let [x, y, z] = acceleration(&console(serial, &["get", "acceleration"])?)?;
    let set = |dx: f32| {
        console(
            serial,
            &["set", "acceleration", &format!("{}:{y}:{z}", x + dx)],
        )
        .map(drop)
    };
    let gesture = [15., -15., 15., -15.].into_iter().try_for_each(|step| {
        set(step)?;
        thread::sleep(Duration::from_millis(85));
        Ok::<_, String>(())
    });
    let restored = set(0.);
    match (gesture, restored) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) => Err(error),
        (gesture, Err(error)) => Err(format!(
            "{}无法恢复原加速度 · {error}",
            gesture.err().map(|e| format!("{e} · ")).unwrap_or_default()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn console_requires_three_finite_axes_and_an_emulator_serial() {
        assert_eq!(
            acceleration("acceleration = -1:9.5:0\r\r\nOK").unwrap(),
            [-1., 9.5, 0.]
        );
        for bad in [
            "KO: missing sensor",
            "acceleration = nan:0:0",
            "acceleration = 1:2",
            "acceleration = 1:2:3:4",
        ] {
            assert!(acceleration(bad).is_err());
        }
        assert!(supports_shake("emulator-5554"));
        assert!(!supports_shake("192.168.1.12:5555"));
    }
}

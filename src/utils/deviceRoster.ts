export interface AdbDevice {
  serial: string;
  status: string;
  model?: string | null;
  usb?: boolean;
}

export function mergeDeviceRoster(previous: AdbDevice[], incoming: AdbDevice[], selected: string): AdbDevice[] {
  const known = new Map(previous.map(device => [device.serial, device]));
  if (selected && !known.has(selected)) known.set(selected, { serial: selected, status: "offline" });
  const live = new Set(incoming.map(device => device.serial));
  const next = [
    ...incoming.map(device => ({ ...device, model: device.model || known.get(device.serial)?.model })),
    ...Array.from(known.values()).filter(device => !live.has(device.serial)).map(device => ({ ...device, status: "offline" })),
  ];
  return next.length === previous.length && next.every((device, index) => {
    const last = previous[index];
    return device.serial === last.serial && device.status === last.status && device.model === last.model && device.usb === last.usb;
  }) ? previous : next;
}

export function deviceTransport(device: AdbDevice) {
  if (/^emulator-\d+$/.test(device.serial)) return "emulator";
  if (!device.usb && (/:\d+$/.test(device.serial) || /\._adb(?:-tls)?-connect\._tcp\.?$/i.test(device.serial))) return "wifi";
  return "usb";
}

export function deviceName(device: AdbDevice) {
  const endpoint = device.serial.replace(/\._adb(?:-tls)?-connect\._tcp\.?$/i, "");
  return device.model ? `${device.model} · ${endpoint}` : endpoint;
}

export function deviceCaptureName(serial: string, kind: "screen" | "mirror" | "record", extension: string) {
  const label = serial.replace(/[^\w-]+/g, "_").slice(0, 80) || "device";
  return `droidpilot_${label}_${kind}.${extension}`;
}

//! Simulated Moonraker host features: power devices, update manager and G-code history.

use serde_json::{Value, json};
use std::collections::VecDeque;

const GCODE_STORE_SIZE: usize = 200;

#[derive(Debug, Clone)]
struct PowerDevice {
    name: &'static str,
    on: bool,
    locked_while_printing: bool,
}

#[derive(Debug, Clone)]
pub struct Host {
    power_devices: Vec<PowerDevice>,
    gcode_store: VecDeque<Value>,
    /// The components `machine.update.upgrade` has brought up to date.
    updated: Vec<String>,
}

impl Default for Host {
    fn default() -> Self {
        Self {
            power_devices: vec![
                PowerDevice { name: "printer", on: true, locked_while_printing: true },
                PowerDevice { name: "light", on: false, locked_while_printing: false },
            ],
            gcode_store: VecDeque::new(),
            updated: Vec::new(),
        }
    }
}

impl Host {
    pub fn power_devices(&self) -> Value {
        let devices: Vec<Value> = self.power_devices.iter().map(device_json).collect();
        json!({ "devices": devices })
    }

    /// Switches a device; `printing` locks devices with `locked_while_printing`.
    pub fn set_power(&mut self, name: &str, action: &str, printing: bool) -> Result<Value, String> {
        let device = self
            .power_devices
            .iter_mut()
            .find(|device| device.name == name)
            .ok_or_else(|| format!("No valid device named {name}"))?;
        if printing && device.locked_while_printing {
            return Err(format!("Unable to change power for {name} while printing"));
        }
        device.on = match action {
            "on" => true,
            "off" => false,
            "toggle" => !device.on,
            other => return Err(format!("Invalid power action '{other}'")),
        };
        Ok(json!({ name: if device.on { "on" } else { "off" } }))
    }

    pub fn device_notification(&self, name: &str) -> Option<Value> {
        self.power_devices.iter().find(|device| device.name == name).map(device_json)
    }

    fn is_updated(&self, name: &str) -> bool {
        self.updated.iter().any(|updated| updated == name)
    }

    pub fn update_status(&self) -> Value {
        let klipper = self.klipper_status();
        let mainsail = if self.is_updated("mainsail") { "v2.15.0" } else { "v2.14.0" };
        json!({
            "busy": false,
            "github_rate_limit": 60,
            "github_requests_remaining": 55,
            "github_limit_reset_time": 1_700_000_000,
            "version_info": {
                "system": { "name": "system", "configured_type": "system", "package_count": 2, "package_list": ["libc6", "openssl"] },
                "moonraker": { "name": "moonraker", "configured_type": "git_repo", "version": "v0.9.3-50", "remote_version": "v0.9.3-50", "is_valid": true, "commits_behind_count": 0 },
                "klipper": klipper,
                // `net_deploy.py` l.488-502: owner and repo_name are the GitHub repository; Moonraker reports no release text.
                "mainsail": { "name": "mainsail", "configured_type": "web", "owner": "mainsail-crew", "repo_name": "mainsail", "version": mainsail, "remote_version": "v2.15.0", "is_valid": true, "warnings": [], "anomalies": [] },
                // `git_deploy.py` l.1057: `is_dirty` from `git describe --dirty`; the warning text is l.756-760.
                "crowsnest": { "name": "crowsnest", "configured_type": "git_repo", "version": "v4.1.12", "remote_version": "v4.1.12", "is_valid": true, "commits_behind_count": 0, "is_dirty": true, "warnings": ["Repo is dirty.  Detected the following modified files: ['tools/install.sh']"], "anomalies": [] },
                "moonraker-timelapse": { "name": "moonraker-timelapse", "configured_type": "git_repo", "version": "v0.0.1-150", "remote_version": "v0.0.1-150", "is_valid": true, "commits_behind_count": 0 },
                "sailhand": { "name": "sailhand", "configured_type": "zip", "owner": "freakydude", "repo_name": "sailhand", "version": "v0.2.3", "remote_version": "v0.2.3" },
            }
        })
    }

    /// `git_deploy.py` l.1040-1067. `commits_behind` holds at most 30 untagged commits plus the tagged ones
    /// (l.380-387, newest first); `date` is the commit time as text (`%ct`, l.197), `message` is the body without the
    /// subject and left out when empty (l.1014-1017), `tag` is null for an untagged commit.
    fn klipper_status(&self) -> Value {
        let behind = !self.is_updated("klipper");
        let commits = if behind {
            json!([
                { "sha": "9f2c1a7e5b3d4c6a8e0f1b2c3d4e5f6a7b8c9d0e", "author": "Kevin O'Connor", "date": "1735000000", "subject": "klippy: Fix homing retract on a delayed endstop", "message": "The retract move started before the endstop state was read.\n\nSigned-off-by: Kevin O'Connor <kevin@koconnor.net>", "tag": null },
                { "sha": "7a1b2c3d4e5f60718293a4b5c6d7e8f9a0b1c2d3", "author": "Dmitry Butyugin", "date": "1734900000", "subject": "input_shaper: Keep the shaper after a config reload", "tag": null },
                { "sha": "5d4c3b2a1908f7e6d5c4b3a2918f7e6d5c4b3a29", "author": "Kevin O'Connor", "date": "1734800000", "subject": "docs: Update the Status_Reference for the new bed_mesh fields", "message": "Also fix a broken link.", "tag": null },
                { "sha": "3c2b1a0f9e8d7c6b5a4938271605f4e3d2c1b0a9", "author": "Kevin O'Connor", "date": "1734700000", "subject": "klipper: Release v0.13.0-110", "tag": "v0.13.0-110" },
            ])
        } else {
            json!([])
        };
        json!({
            "name": "klipper", "configured_type": "git_repo", "is_valid": true, "is_dirty": false, "detached": false,
            "version": if behind { "v0.13.0-100" } else { "v0.13.0-120" },
            "remote_version": "v0.13.0-120",
            "commits_behind_count": if behind { 20 } else { 0 },
            "commits_behind": commits,
            "warnings": [], "anomalies": []
        })
    }

    /// `machine.update.upgrade`: like Moonraker, refuses a name that is not exactly a section of the update manager
    /// (`Sailhand` for `sailhand` fails); without a name everything is updated.
    pub fn upgrade(&mut self, name: Option<&str>) -> Result<(), String> {
        if let Some(name) = name
            && self.update_status()["version_info"].get(name).is_none()
        {
            return Err(format!("Updater {name} not available"));
        }
        for component in ["klipper", "mainsail"] {
            if name.is_none_or(|name| name == component) && !self.is_updated(component) {
                self.updated.push(component.to_owned());
            }
        }
        Ok(())
    }

    /// Subset of `machine.system_info`: distribution and network interfaces.
    pub fn system_info(&self) -> Value {
        json!({ "system_info": {
            "provider": "systemd_dbus",
            "distribution": { "name": "Debian GNU/Linux 12 (bookworm)", "id": "debian", "version": "12" },
            "network": {
                "wlan0": { "mac_address": "b8:27:eb:00:00:01", "ip_addresses": [
                    { "family": "ipv4", "address": "192.168.1.57", "is_link_local": false },
                    { "family": "ipv6", "address": "fe80::ba27:ebff:fe00:1", "is_link_local": true }
                ]},
                "eth0": { "mac_address": "b8:27:eb:00:00:02", "ip_addresses": [
                    { "family": "ipv4", "address": "192.168.1.42", "is_link_local": false }
                ]}
            }
        }})
    }

    pub fn record(&mut self, kind: &str, message: &str, time: f64) {
        if self.gcode_store.len() == GCODE_STORE_SIZE {
            self.gcode_store.pop_front();
        }
        self.gcode_store.push_back(json!({ "message": message, "time": time, "type": kind }));
    }

    pub fn gcode_store(&self, count: Option<usize>) -> Value {
        let count = count.unwrap_or(self.gcode_store.len()).min(self.gcode_store.len());
        let items: Vec<&Value> = self.gcode_store.iter().skip(self.gcode_store.len() - count).collect();
        json!({ "gcode_store": items })
    }
}

fn device_json(device: &PowerDevice) -> Value {
    json!({
        "device": device.name,
        "status": if device.on { "on" } else { "off" },
        "locked_while_printing": device.locked_while_printing,
        "type": "gpio",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_power_respects_print_lock() {
        let mut host = Host::default();

        assert_eq!(host.set_power("light", "toggle", true).unwrap(), json!({ "light": "on" }));
        assert!(host.set_power("printer", "off", true).is_err());
        assert_eq!(host.set_power("printer", "off", false).unwrap(), json!({ "printer": "off" }));
        assert!(host.set_power("nope", "on", false).is_err());
    }

    #[test]
    fn upgrade_brings_klipper_up_to_date() {
        let mut host = Host::default();
        assert_eq!(host.update_status()["version_info"]["klipper"]["commits_behind_count"], 20);

        host.upgrade(Some("klipper")).unwrap();

        assert_eq!(host.update_status()["version_info"]["klipper"]["version"], "v0.13.0-120");
    }

    #[test]
    fn klipper_lists_commits_behind_until_it_is_upgraded() {
        let mut host = Host::default();
        let status = host.update_status();
        let klipper = &status["version_info"]["klipper"];

        assert_eq!(klipper["commits_behind"].as_array().map(Vec::len), Some(4));
        assert_eq!(klipper["commits_behind"][3]["tag"], "v0.13.0-110");
        assert_eq!(status["version_info"]["crowsnest"]["is_dirty"], true);

        host.upgrade(None).unwrap();

        let status = host.update_status();
        assert_eq!(status["version_info"]["klipper"]["commits_behind"], json!([]));
        assert_eq!(status["version_info"]["mainsail"]["version"], "v2.15.0");
    }

    #[test]
    fn upgrade_refuses_a_name_that_is_not_exactly_a_section() {
        let mut host = Host::default();

        assert_eq!(host.upgrade(Some("Sailhand")), Err("Updater Sailhand not available".to_owned()));
        assert_eq!(host.upgrade(Some("sailhand")), Ok(()));
    }

    #[test]
    fn gcode_store_returns_latest_entries() {
        let mut host = Host::default();
        host.record("command", "G28", 1.0);
        host.record("response", "ok", 2.0);

        let latest = host.gcode_store(Some(1));

        assert_eq!(latest["gcode_store"], json!([{ "message": "ok", "time": 2.0, "type": "response" }]));
    }
}

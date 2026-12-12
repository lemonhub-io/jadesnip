use gtk::glib;
use std::{path::Path, process::Command};

const CHANNEL: &str = "xfce4-keyboard-shortcuts";
const CUSTOM: &str = "/commands/custom/";

pub fn setup() -> Result<bool, Box<dyn std::error::Error>> {
    let output = Command::new("xfconf-query")
        .args(["--channel", CHANNEL, "--list", "--verbose"])
        .output()
        .map_err(|error| format!("无法启动 XFCE 快捷键配置工具 {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "无法读取 XFCE 快捷键 {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into());
    }
    let settings = String::from_utf8(output.stdout)?;
    let entries: Vec<_> = settings
        .lines()
        .filter_map(|line| {
            let (property, value) = line.trim().split_once(char::is_whitespace)?;
            Some((property, value.trim()))
        })
        .collect();
    if !entries.contains(&("/commands/custom/override", "true")) {
        return Err("请在已登录的 XFCE 桌面会话中配置快捷键".into());
    }

    let wm_prefix = if entries.contains(&("/xfwm4/custom/override", "true")) {
        "/xfwm4/custom/"
    } else {
        "/xfwm4/default/"
    };
    let stock_print = entries.iter().find_map(|&(property, value)| {
        (property == "/commands/default/Print"
            && executable_name(value) == Some("xfce4-screenshooter".into()))
        .then_some(value)
    });
    let launch = glib::shell_quote(std::env::current_exe()?);
    let mut all_configured = true;
    for (label, accelerator) in [("Super+Shift+S", "<Shift><Super>s"), ("Print", "Print")] {
        let key = gtk::accelerator_parse(accelerator);
        let matches = |property: &str, prefix: &str| {
            property
                .strip_prefix(prefix)
                .is_some_and(|name| gtk::accelerator_parse(name) == key)
        };
        if entries
            .iter()
            .any(|&(property, _)| matches(property, wm_prefix))
        {
            eprintln!("{label} 已被窗口管理器占用");
            all_configured = false;
            continue;
        }

        let current: Vec<_> = entries
            .iter()
            .filter(|&&(property, _)| matches(property, CUSTOM))
            .collect();
        if current.len() > 1 {
            eprintln!("{label} 存在重复绑定");
            all_configured = false;
            continue;
        }
        let default_path = format!("{CUSTOM}{accelerator}");
        let property = if let Some(&&(property, command)) = current.first() {
            if executable_name(command)
                .is_some_and(|name| name == "jadesnip" || name == "screenshoot")
            {
                println!("{label} 已绑定");
                continue;
            }
            if accelerator != "Print" || Some(command) != stock_print {
                eprintln!("{label} 已被其他命令占用");
                all_configured = false;
                continue;
            }
            property
        } else {
            &default_path
        };

        let status = Command::new("xfconf-query")
            .args([
                "--channel",
                CHANNEL,
                "--property",
                property,
                "--create",
                "--type",
                "string",
                "--set",
            ])
            .arg(&launch)
            .status()?;
        if status.success() {
            println!("{label} 已绑定");
        } else {
            eprintln!("{label} 绑定失败");
            all_configured = false;
        }
    }
    Ok(all_configured)
}

fn executable_name(command: &str) -> Option<std::ffi::OsString> {
    let args = glib::shell_parse_argv(command).ok()?;
    Some(Path::new(args.first()?).file_name()?.to_owned())
}

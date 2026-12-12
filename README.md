# ScreenShoot

适用于 Zorin OS 17 的 X11 截图工具。采用 Rust 和 GTK 3，操作参考 Windows 11 截图工具。

## 安装

从 [GitHub Releases](https://github.com/lemonhub-io/screenshoot/releases) 下载 AMD64 安装包。在下载目录运行以下命令完成安装。

```sh
sudo apt install ./screenshoot_0.1.0_amd64.deb
```

从应用菜单打开 ScreenShoot 即可。Zorin OS 17 Core 或 Pro 如果当前使用 Wayland，请退出会话并改用 X11 登录。

## 快捷键

在 Zorin Lite 打开「设置 → 键盘 → 应用程序快捷键」，为命令 `screenshoot` 绑定 `Super+Shift+S`。也可以把现有的 `Print` 动作改为这个命令。Core 和 Pro 的自定义快捷键位于「设置 → 键盘」。

- 截图时按 `1` 选择矩形，`2` 选择自由形状，`3` 点击窗口，`4` 立即截取全屏，`Esc` 取消。
- 截图立即复制到剪贴板，原图保存为「图片/Screenshots」目录下的 PNG。自由形状之外的区域为透明。
- 点击通知打开预览，可用画笔和荧光笔标注，按 `Ctrl+Z` 撤销，`Ctrl+C` 复制标注结果，`Ctrl+S` 另存，`Ctrl+N` 开始下一次截图。

窗口截图取该窗口在桌面快照中的可见画面。全屏截图覆盖整个虚拟桌面。程序在后台保留最近一次截图和 X11 剪贴板所有权。可运行 `screenshoot --preview` 重开预览，`screenshoot --fullscreen` 直接截全屏，或 `screenshoot --quit` 退出。

## 从源码构建

在 Zorin OS 17 或 Ubuntu 22.04 安装 Rust 稳定版和 GTK 3 开发包。

```sh
sudo apt install build-essential pkg-config libgtk-3-dev
cargo build --release --locked -j 1
./packaging/build-deb.sh
```

安装包位于 `dist/`。

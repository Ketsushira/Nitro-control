# Nitro Control

**English** · [Русский](README.ru.md)

A GTK 4 control center for the **Acer Nitro ANV16S-41** on Linux, written in Rust. It brings the NitroSense features that Linux can actually expose.

> Unofficial project, not affiliated with or endorsed by Acer. The interface is currently **Russian only**.

## Quick install (Arch Linux)

```sh
git clone https://github.com/Ketsushira/Nitro-control.git && cd Nitro-control && ./install.sh
```

The script installs the dependencies with `pacman`, builds a release binary into `~/.local/bin` and adds a menu entry. Run it as your normal user, without `sudo`.

On other distributions install GTK 4 development files and Rust 1.88+, then run `./tools/install-user-app.sh`.

## Features

| Feature | Needs |
| --- | --- |
| CPU, GPU, memory, battery, temperatures, network, 60-minute charts | nothing extra (NVIDIA data needs `nvidia-smi`) |
| Power profiles | kernel `platform_profile` |
| 4-zone keyboard RGB | ENEK5130 HID controller |
| Scenarios with automatic switching when an app starts | nothing extra |
| App launcher with favorites and NVIDIA PRIME launch | NVIDIA driver for PRIME |
| SMART disk check | `smartmontools`, `polkit` |
| Fans, GPU MUX, charge limit, battery calibration, USB charging, LCD overdrive | `linuwu-sense` driver |
| Blue light filter | `wlsunset`, Niri |
| Lower refresh rate on battery | Niri |
| Audio presets | EasyEffects |

Unavailable features are reported as unavailable in the app.

## Compatibility

Built for one model: **Nitro ANV16S-41**, Arch Linux, Niri. Other Acer laptops are untested, and the driver installer refuses to run on them. Details: [docs/HARDWARE.md](docs/HARDWARE.md).

Privileged actions go through `pkexec`, so your desktop needs a running polkit agent.

## Hardware driver (optional)

Open the fans page and press the install button. It builds [Linuwu-Sense](https://github.com/0x7375646F/Linuwu-Sense) at a pinned commit of the **unmerged** [pull request #154](https://github.com/0x7375646F/Linuwu-Sense/pull/154).

**Use at your own risk.** It is a third-party kernel module that replaces `acer_wmi`, and its installer also adds a system service, a `linuwu_sense` group and its own helper tools. You need `dkms`, `git` and headers for the running kernel, and Secure Boot must be off or the module signed. Log out and back in afterwards.

## Niri key binding (optional)

To open the app with the NitroSense key, add this inside `binds` in your Niri config:

```kdl
XF86Presentation { spawn "sh" "-c" "$HOME/.local/bin/nitro-control"; }
```

## Uninstall

```sh
./uninstall.sh
```

To remove the driver as well:

```sh
git clone https://github.com/0x7375646F/Linuwu-Sense.git && cd Linuwu-Sense
git fetch origin refs/pull/154/head && git checkout c8a7c08df7511069fbb5fe261023c0add9032b0d
sudo make uninstall
sudo rm -f /etc/tmpfiles.d/nitro-control-gpu-mode.conf
```

## Development

```sh
cargo run
cargo test
cargo clippy
```

Notes on the Rust concepts used in the code (in Russian): [docs/RUST-LESSONS.md](docs/RUST-LESSONS.md).

## License

[MIT](LICENSE)

# WinIsland

> [!WARNING]
> **📜 License Notice: GNU Affero General Public License v3.0 (AGPLv3)**
> 
> This project is governed by a strong copyleft license. By using, modifying, or distributing this project, you agree to the terms of the AGPLv3. Any modified versions of this software, whether distributed standalone or used to provide a service over a network, must also be made open-source under the same AGPLv3 license.
> 
> *We chose the AGPLv3 license simply to ensure that WinIsland remains permanently free, open-source, and available for everyone to use and improve.*

A highly customizable and native-feeling Dynamic Island implementation for Windows, built with Rust and Slint UI. It seamlessly integrates into your desktop environment, bringing the utility and aesthetics of a top-notch dynamic interface right to your Windows workstation.

## Features

- **Media Controls**: View and control currently playing media using Windows built-in Media Control APIs.
- **Windows Notifications**: Hooks into the native Windows notification system to display rich notifications directly in WinIsland.
- **Native Integration**: 
  - Excluded from the taskbar and Alt+Tab menu for a true widget-like experience.
  - Sits as a topmost window, out of the way but always accessible.
  - Per-Monitor DPI Awareness v2 for crisp, perfectly scaled interfaces.
- **State Persistence**: Remembers your active pages and preferences across reboots.

## Tech Stack

- **[Rust](https://www.rust-lang.org/)**: Safe, fast, and concurrent systems programming.
- **[Slint](https://slint.dev/)**: A modern, lightweight, and scalable UI framework for desktop and embedded apps. 
- **[Windows-rs](https://github.com/microsoft/windows-rs)**: Direct bindings to Windows APIs for rich OS integration.
- **Tokio**: Asynchronous runtime for efficient background processing.

## Getting Started

### Prerequisites

- [Rust toolchain](https://rustup.rs/) (edition 2024 compatible)
- Windows 10 or 11 (due to Windows API dependencies)

### Installation

1. Clone the repository:
   ```cmd
   git clone https://github.com/kekn9ne/WinIsland.git
   cd WinIsland
   ```

2. Build and run the project:
   ```cmd
   cargo run --release
   ```

## Configuration

State is saved automatically to `dynamic_island_state.json` in the same directory as the executable.

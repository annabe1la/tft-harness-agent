@echo off
chcp 65001 >nul
title TFT Harness2 Pure Rust + CPUI Release Builder

echo [1/2] 正在编译纯 Rust + CPUI 原生 Release 单文件程序...
cargo build --release
if %errorlevel% neq 0 (
    echo 编译失败，请确保已安装 Rust 1.89+ (rustup update stable) 及 Visual Studio C++ Build Tools。
    pause
    exit /b 1
)

echo [2/2] 编译完成！正在启动原生双窗口客户端（主控推演台 + 鼠标穿透悬浮窗）...
start "" "target\release\tft-harness-agent.exe"

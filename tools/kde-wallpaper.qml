// A KDE-like wallpaper for headless screenshots: teal with a diagonal light stripe (shows blur or its absence).
import QtQuick
import QtQuick.Window
Window {
    visible: true
    visibility: Window.FullScreen
    flags: Qt.FramelessWindowHint | Qt.WindowStaysOnBottomHint
    color: "#1f6f78"
    title: "wallpaper"
    Rectangle { width: 120; height: parent.height * 3; x: parent.width * 0.12; y: -parent.height; rotation: 28; color: "#d9f2ee"; opacity: 0.9 }
    Rectangle { width: 30; height: parent.height * 3; x: parent.width * 0.30; y: -parent.height; rotation: 28; color: "#f5c76b" }
    Repeater { model: 24; Rectangle { x: 0; y: index * 60; width: parent.width; height: 2; color: "#0e3d44" } }
}

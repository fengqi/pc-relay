#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
APP_NAME="PCRelayMac.app"
APP_PATH="$ROOT_DIR/build/$APP_NAME"
VOL_NAME="PC Relay"
OUT_DMG="${DMG_OUTPUT:-$ROOT_DIR/build/PCRelayMac-macos-arm64.dmg}"

SKIP_APP_BUILD=0
for arg in "$@"; do
    case "$arg" in
        --skip-app-build) SKIP_APP_BUILD=1 ;;
        *)
            echo "Unknown argument: $arg" >&2
            exit 1
            ;;
    esac
done

if [ "$SKIP_APP_BUILD" -eq 0 ] || [ ! -d "$APP_PATH" ]; then
    "$ROOT_DIR/scripts/build_app.sh"
fi

if [ ! -d "$APP_PATH" ]; then
    echo "App bundle not found: $APP_PATH" >&2
    exit 1
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/pcrelay-dmg.XXXXXX")"
STAGE_DIR="$TMP_DIR/stage"
RW_DMG="$TMP_DIR/PCRelayMac-rw.dmg"
MOUNT_DEV=""
MOUNT_DIR=""

cleanup() {
    if [ -n "$MOUNT_DEV" ]; then
        hdiutil detach "$MOUNT_DEV" -quiet >/dev/null 2>&1 || hdiutil detach "$MOUNT_DEV" -force -quiet >/dev/null 2>&1 || true
    fi
    rm -rf "$TMP_DIR"
}
trap cleanup EXIT

mkdir -p "$STAGE_DIR/.background" "$(dirname "$OUT_DMG")"
# Prevent Spotlight (mds) from indexing the temporary mounted DMG volume and causing EBUSY on detach.
touch "$STAGE_DIR/.metadata_never_index"
ditto "$APP_PATH" "$STAGE_DIR/$APP_NAME"
ln -s /Applications "$STAGE_DIR/Applications"

# Generate a clean 600x380 (@2x 1200x760, 144 DPI) drag-to-Applications background using native AppKit/CoreGraphics.
BG_PNG="$STAGE_DIR/.background/background.png"
swift - "$BG_PNG" <<'SWIFT'
import AppKit
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers

let outPath = CommandLine.arguments[1]
let widthPt = 600
let heightPt = 380
let scale = 2
let widthPx = widthPt * scale
let heightPx = heightPt * scale

let colorSpace = CGColorSpaceCreateDeviceRGB()
guard let ctx = CGContext(
    data: nil,
    width: widthPx,
    height: heightPx,
    bitsPerComponent: 8,
    bytesPerRow: 0,
    space: colorSpace,
    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
) else {
    fputs("Failed to create CGContext\n", stderr)
    exit(1)
}

ctx.scaleBy(x: CGFloat(scale), y: CGFloat(scale))

// Subtle vertical light background gradient.
let colors = [
    CGColor(red: 0.965, green: 0.973, blue: 0.988, alpha: 1.0),
    CGColor(red: 0.996, green: 0.998, blue: 1.000, alpha: 1.0),
] as CFArray
if let gradient = CGGradient(colorsSpace: colorSpace, colors: colors, locations: [0.0, 1.0]) {
    ctx.drawLinearGradient(
        gradient,
        start: CGPoint(x: 0, y: 0),
        end: CGPoint(x: 0, y: CGFloat(heightPt)),
        options: []
    )
}

// Dashed drop target card behind Applications icon on the right (Finder {435, 180} -> CG y = 200).
let dropRect = CGRect(x: 365, y: 128, width: 140, height: 144)
let dropPath = CGPath(roundedRect: dropRect, cornerWidth: 18, cornerHeight: 18, transform: nil)
ctx.saveGState()
ctx.addPath(dropPath)
ctx.setFillColor(CGColor(red: 0.22, green: 0.45, blue: 0.95, alpha: 0.045))
ctx.fillPath()
ctx.addPath(dropPath)
ctx.setStrokeColor(CGColor(red: 0.22, green: 0.45, blue: 0.95, alpha: 0.24))
ctx.setLineWidth(1.5)
ctx.setLineDash(phase: 0, lengths: [6, 5])
ctx.strokePath()
ctx.restoreGState()

// Center arrow pointing from PCRelayMac.app (x=165) to Applications (x=435) at CG y=200.
ctx.saveGState()
ctx.setStrokeColor(CGColor(red: 0.20, green: 0.42, blue: 0.88, alpha: 0.85))
ctx.setLineWidth(3.0)
ctx.setLineCap(.round)
ctx.setLineJoin(.round)
ctx.move(to: CGPoint(x: 266, y: 200))
ctx.addLine(to: CGPoint(x: 330, y: 200))
ctx.move(to: CGPoint(x: 318, y: 212))
ctx.addLine(to: CGPoint(x: 332, y: 200))
ctx.addLine(to: CGPoint(x: 318, y: 188))
ctx.strokePath()
ctx.restoreGState()

// Draw header and footer instruction text with NSGraphicsContext (flipped = false matches CG coordinates).
let nsCtx = NSGraphicsContext(cgContext: ctx, flipped: false)
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = nsCtx

let para = NSMutableParagraphStyle()
para.alignment = .center

let titleAttr: [NSAttributedString.Key: Any] = [
    .font: NSFont.systemFont(ofSize: 20, weight: .semibold),
    .foregroundColor: NSColor(calibratedRed: 0.11, green: 0.14, blue: 0.20, alpha: 1.0),
    .paragraphStyle: para,
]
NSString(string: "PC Relay").draw(in: NSRect(x: 0, y: 320, width: widthPt, height: 30), withAttributes: titleAttr)

let subAttr: [NSAttributedString.Key: Any] = [
    .font: NSFont.systemFont(ofSize: 12.5, weight: .regular),
    .foregroundColor: NSColor(calibratedRed: 0.36, green: 0.40, blue: 0.48, alpha: 1.0),
    .paragraphStyle: para,
]
NSString(string: "将 PC Relay 拖入右侧「应用程序」文件夹完成安装").draw(
    in: NSRect(x: 0, y: 42, width: widthPt, height: 22),
    withAttributes: subAttr
)

let subEnAttr: [NSAttributedString.Key: Any] = [
    .font: NSFont.systemFont(ofSize: 11.5, weight: .regular),
    .foregroundColor: NSColor(calibratedRed: 0.50, green: 0.54, blue: 0.62, alpha: 1.0),
    .paragraphStyle: para,
]
NSString(string: "Drag PC Relay into Applications to install").draw(
    in: NSRect(x: 0, y: 22, width: widthPt, height: 18),
    withAttributes: subEnAttr
)

NSGraphicsContext.restoreGraphicsState()

guard let cgImage = ctx.makeImage() else {
    fputs("Failed to render background image\n", stderr)
    exit(1)
}

let url = URL(fileURLWithPath: outPath)
guard let dest = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil) else {
    fputs("Failed to create PNG destination\n", stderr)
    exit(1)
}
let props: [CFString: Any] = [
    kCGImagePropertyDPIWidth: 144,
    kCGImagePropertyDPIHeight: 144,
]
CGImageDestinationAddImage(dest, cgImage, props as CFDictionary)
if !CGImageDestinationFinalize(dest) {
    fputs("Failed to write PNG\n", stderr)
    exit(1)
}
SWIFT

# Create writable DMG with headroom for Finder .DS_Store metadata (UDZO strips free space afterwards).
STAGE_KB="$(du -sk "$STAGE_DIR" | awk '{print $1}')"
DMG_MB=$(( (STAGE_KB / 1024) + 24 ))
hdiutil create \
    -volname "$VOL_NAME" \
    -srcfolder "$STAGE_DIR" \
    -size "${DMG_MB}m" \
    -fs HFS+ \
    -fsargs "-c c=64,a=16,e=16" \
    -format UDRW \
    -ov \
    "$RW_DMG" >/dev/null

ATTACH_OUT="$(hdiutil attach -readwrite -noverify -noautoopen "$RW_DMG")"
MOUNT_DEV="$(echo "$ATTACH_OUT" | awk 'NR==1 {print $1}')"
MOUNT_DIR="$(echo "$ATTACH_OUT" | awk -F'\t' '/\/Volumes\// {print $NF; exit}')"

if [ -z "$MOUNT_DIR" ] || [ ! -d "$MOUNT_DIR" ]; then
    echo "Failed to mount temporary DMG" >&2
    exit 1
fi
ACTUAL_VOL_NAME="$(basename "$MOUNT_DIR")"

# Configure Finder window layout (gracefully ignored in headless environments without WindowServer).
if osascript <<EOF >/dev/null 2>&1
tell application "Finder"
    tell disk "$ACTUAL_VOL_NAME"
        open
        set current view of container window to icon view
        set toolbar visible of container window to false
        set statusbar visible of container window to false
        set the bounds of container window to {200, 120, 800, 500}
        set viewOptions to the icon view options of container window
        set arrangement of viewOptions to not arranged
        set icon size of viewOptions to 112
        set text size of viewOptions to 13
        set background picture of viewOptions to file ".background:background.png"
        set position of item "$APP_NAME" of container window to {165, 180}
        set position of item "Applications" of container window to {435, 180}
        update without registering applications
        delay 2
        close
    end tell
end tell
EOF
then
    echo "Configured Finder DMG window layout"
else
    echo "Warning: Finder layout step skipped (no GUI session); DMG still contains App and Applications link." >&2
fi

# Hide helper files if SetFile is available.
if command -v SetFile >/dev/null 2>&1; then
    SetFile -a V "$MOUNT_DIR/.background" || true
    SetFile -a V "$MOUNT_DIR/.metadata_never_index" || true
fi

chmod -Rf go-w "$MOUNT_DIR" >/dev/null 2>&1 || true
sync
sleep 2

# Retry detach to avoid transient EBUSY (exit code 16) while Finder/mds finishes flushing metadata.
DETACHED=0
for attempt in 1 2 3 4 5 6; do
    if [ "$attempt" -le 3 ]; then
        if hdiutil detach "$MOUNT_DEV"; then
            DETACHED=1
            break
        fi
    else
        if hdiutil detach "$MOUNT_DEV" -force; then
            DETACHED=1
            break
        fi
    fi
    echo "hdiutil detach attempt $attempt busy, retrying in 2s..." >&2
    sleep 2
done

if [ "$DETACHED" -ne 1 ]; then
    echo "Failed to detach temporary DMG device: $MOUNT_DEV" >&2
    exit 1
fi
MOUNT_DEV=""

rm -f "$OUT_DMG"
hdiutil convert "$RW_DMG" -format UDZO -imagekey zlib-level=9 -ov -o "$OUT_DMG"
echo "Built DMG: $OUT_DMG"

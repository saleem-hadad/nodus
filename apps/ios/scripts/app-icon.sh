#!/bin/bash
# Makes the app's icon, Nodus/Assets.xcassets/AppIcon.appiconset/AppIcon.png,
# from apps/ios/AppIcon.svg: drawn by headless Chrome at 1024 × 1024, then
# without its alpha channel, which App Store Connect turns away.
#
#   apps/ios/scripts/app-icon.sh
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ios=$(cd "$here/.." && pwd)
out="$ios/Nodus/Assets.xcassets/AppIcon.appiconset/AppIcon.png"
chrome=${CHROME:-"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

"$chrome" --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=1 \
  --user-data-dir="$work/profile" --window-size=1024,1024 \
  --screenshot="$work/drawn.png" "file://$ios/AppIcon.svg" 2>/dev/null

cat > "$work/opaque.swift" <<'SWIFT'
import CoreGraphics
import Foundation
import ImageIO

let args = CommandLine.arguments
guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: args[1]) as CFURL, nil),
      let image = CGImageSourceCreateImageAtIndex(source, 0, nil),
      image.width == 1024, image.height == 1024,
      let context = CGContext(data: nil, width: 1024, height: 1024, bitsPerComponent: 8, bytesPerRow: 0,
                              space: CGColorSpace(name: CGColorSpace.sRGB)!,
                              bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
else { fatalError("Chrome didn't draw a 1024 × 1024 picture") }
context.draw(image, in: CGRect(x: 0, y: 0, width: 1024, height: 1024))
let destination = CGImageDestinationCreateWithURL(URL(fileURLWithPath: args[2]) as CFURL, "public.png" as CFString, 1, nil)!
CGImageDestinationAddImage(destination, context.makeImage()!, nil)
guard CGImageDestinationFinalize(destination) else { fatalError("Couldn't write \(args[2])") }
SWIFT
xcrun swift "$work/opaque.swift" "$work/drawn.png" "$out"
echo "$out"

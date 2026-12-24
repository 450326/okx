import Foundation
import CoreGraphics
import ImageIO

var visible = false
for path in CommandLine.arguments.dropFirst() {
    guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil),
          let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else { continue }
    let width = 180, height = 180
    var pixels = [UInt8](repeating: 0, count: width * height * 4)
    pixels.withUnsafeMutableBytes { raw in
        guard let bitmap = CGContext(data: raw.baseAddress, width: width, height: height,
            bitsPerComponent: 8, bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return }
        bitmap.draw(image, in: CGRect(x: 0, y: 0, width: CGFloat(width), height: CGFloat(height)))
    }
    // Ignore the system status region. Check for the app's green controls and text.
    var green = 0, light = 0
    for y in 0..<height {
        for x in 0..<(width * 3 / 4) {
            let i = (y * width + x) * 4
            let r = Int(pixels[i]), g = Int(pixels[i+1]), b = Int(pixels[i+2])
            if g > 85 && g > r + 30 && g > b { green += 1 }
            if min(r, g, b) > 110 { light += 1 }
        }
    }
    print("\(path) \(image.width)x\(image.height) green=\(green) light=\(light)")
    if green > 4 && light > 12 { visible = true }
}
if !visible { fatalError("No visible app on either Duo display") }

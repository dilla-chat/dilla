import SwiftUI
import Testing
import UIKit

import DillaUI

/// The icon's pictures are the drawing of the design, `BrandMark`. After a change of it, TEST_RUNNER_WRITE_ICON=1 writes them anew.
@MainActor @Suite struct AppIconTests {
  @Test(arguments: BrandMark.Version.allCases) func theIconIsTheDrawing(version: BrandMark.Version) throws {
    let file = URL(filePath: #filePath).deletingLastPathComponent().appending(path: "../App/Assets.xcassets/AppIcon.appiconset/\(version).png").standardized
    let drawn = try #require(pixels(of: BrandMark(version, size: 1024, isRounded: false)))
    if ProcessInfo.processInfo.environment["WRITE_ICON"] != nil { try #require(UIImage(cgImage: drawn).pngData()).write(to: file) }
    let kept = try #require(UIImage(contentsOfFile: file.path)?.cgImage)
    #expect(kept.width == 1024 && kept.height == 1024)
    #expect(kept.alphaInfo == .none || kept.alphaInfo == .noneSkipLast || kept.alphaInfo == .noneSkipFirst, "an icon has no hole")
    let one = try bytes(drawn), other = try bytes(kept)
    #expect(zip(one, other).filter { abs(Int($0) - Int($1)) > 24 }.count < 1024, "the picture is of another drawing")
  }

  private func pixels(of view: some View) -> CGImage? {
    let drawing = ImageRenderer(content: view)
    drawing.isOpaque = true
    return drawing.cgImage
  }

  private func bytes(_ image: CGImage) throws -> [UInt8] {
    var bytes = [UInt8](repeating: 0, count: 1024 * 1024 * 4)
    let space = try #require(CGColorSpace(name: CGColorSpace.sRGB))
    try bytes.withUnsafeMutableBytes { room in
      let paper = try #require(CGContext(data: room.baseAddress, width: 1024, height: 1024, bitsPerComponent: 8, bytesPerRow: 4096, space: space, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
      paper.draw(image, in: CGRect(x: 0, y: 0, width: 1024, height: 1024))
    }
    return bytes
  }
}

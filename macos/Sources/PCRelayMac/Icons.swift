import AppKit

/// Native vector rendering of the Stitch "Relay Arc" menu bar template icon (18x18 pt).
enum MenuBarIcon {
    static func make(active: Bool) -> NSImage {
        let size = NSSize(width: 18, height: 18)
        let image = NSImage(size: size, flipped: true) { _ in
            NSColor.black.setStroke()
            NSColor.black.setFill()

            // Phone outline: rect(2, 7, 4.5x8, rx=1)
            let phone = NSBezierPath(roundedRect: NSRect(x: 2.0, y: 7.0, width: 4.5, height: 8.0), xRadius: 1.0, yRadius: 1.0)
            phone.lineWidth = 1.5
            phone.stroke()

            // Desktop monitor outline: rect(8.5, 5.5, 7.5x6, rx=1)
            let monitor = NSBezierPath(roundedRect: NSRect(x: 8.5, y: 5.5, width: 7.5, height: 6.0), xRadius: 1.0, yRadius: 1.0)
            monitor.lineWidth = 1.5
            monitor.stroke()

            // Monitor stand: M10.5 14 H14
            let stand = NSBezierPath()
            stand.move(to: NSPoint(x: 10.5, y: 14.0))
            stand.line(to: NSPoint(x: 14.0, y: 14.0))
            stand.lineWidth = 1.5
            stand.lineCapStyle = .round
            stand.stroke()

            // Relay arc: M4.2 5 C5.2 3.2 7.4 2.5 9.4 3.2
            let arc = NSBezierPath()
            arc.move(to: NSPoint(x: 4.2, y: 5.0))
            arc.curve(
                to: NSPoint(x: 9.4, y: 3.2),
                controlPoint1: NSPoint(x: 5.2, y: 3.2),
                controlPoint2: NSPoint(x: 7.4, y: 2.5)
            )
            arc.lineWidth = 1.5
            arc.lineCapStyle = .round
            arc.stroke()

            if active {
                // Active status pulse dot: circle(13.5, 3.5, r=2.0)
                let dot = NSBezierPath(ovalIn: NSRect(x: 11.5, y: 1.5, width: 4.0, height: 4.0))
                dot.fill()
            }

            return true
        }
        image.isTemplate = true
        return image
    }
}

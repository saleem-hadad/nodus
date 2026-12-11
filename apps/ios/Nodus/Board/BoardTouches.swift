import NodusKit
import PencilKit
import SwiftUI
import UIKit

/// What the iPad's fingers and Pencil do on a board (27 MOB-220…MOB-231),
/// caught by UIKit, where one finger and two can be told apart: a
/// `PKCanvasView` over the board that only ever holds the stroke being
/// drawn, with the board's own gestures on it.
///
/// - Two fingers always pan and pinch, whatever tool is picked (MOB-220).
/// - One finger taps, double-taps, long-presses and drags (MOB-221…MOB-226),
///   unless `Pen` is picked, when it draws (MOB-229).
/// - Pencil always draws (MOB-230): the canvas takes Pencil's touches only,
///   unless `Pen` is picked. Its double-tap or squeeze toggles the eraser
///   (MOB-231), which takes Pencil's touches instead of the canvas; with
///   `Pen` picked, a finger's drag erases too.
///
/// A finished stroke goes to `events.stroke` as board points
/// (`InkCapture`), and the canvas is cleared: the board draws it from then
/// on.
struct BoardTouches: UIViewRepresentable {
    /// What the board does with each touch, in the view's points.
    struct Events {
        var viewport: () -> BoardViewport
        var setViewport: (BoardViewport) -> Void
        var zoomRange: ClosedRange<Double>
        var tap: (CGPoint) -> Void
        var doubleTap: (CGPoint) -> Void
        var longPress: (CGPoint) -> Void
        /// One finger dragging: from where it came down, to where it is.
        var drag: (DragPhase, CGPoint, CGPoint) -> Void
        /// The eraser's path so far, and whether it's done.
        var erase: ([CGPoint], Bool) -> Void
        var stroke: ([Double], BoardViewport) -> Void
        var toggleEraser: () -> Void
    }

    enum DragPhase {
        case began, changed, ended
        /// A second finger came down: two fingers move the board instead.
        case cancelled
    }

    let events: Events
    /// `Pen` is picked: one finger draws.
    let pen: Bool
    let erasing: Bool
    /// The board can be changed: Pencil draws (MOB-235).
    let draws: Bool
    /// The pen's colour, as the board draws it here.
    let ink: UIColor

    func makeCoordinator() -> Coordinator {
        Coordinator(events)
    }

    func makeUIView(context: Context) -> PKCanvasView {
        let canvas = PKCanvasView()
        canvas.backgroundColor = .clear
        canvas.isOpaque = false
        canvas.isScrollEnabled = false
        canvas.minimumZoomScale = 1
        canvas.maximumZoomScale = 1
        canvas.contentInsetAdjustmentBehavior = .never
        canvas.delegate = context.coordinator
        // The board's things are elements of their own, under it.
        canvas.accessibilityElementsHidden = true
        context.coordinator.attach(to: canvas)
        return canvas
    }

    func updateUIView(_ canvas: PKCanvasView, context: Context) {
        let coordinator = context.coordinator
        coordinator.events = events
        coordinator.pen = pen
        coordinator.erasing = erasing
        coordinator.draws = draws
        canvas.drawingPolicy = pen && !erasing ? .anyInput : .pencilOnly
        if draws, !erasing {
            let zoom = events.viewport().zoom
            // PencilKit draws its colours for a light page, and turns them
            // for a dark one.
            let light =
                canvas.traitCollection.userInterfaceStyle == .dark
                ? PKInkingTool.convertColor(ink, from: .dark, to: .light) : ink
            canvas.tool = PKInkingTool(.monoline, color: light, width: InkCapture.screenWidth(zoom: zoom))
        } else {
            // Nothing is drawn: the canvas holds no ink for its eraser to
            // take, and the board's eraser has the touches.
            canvas.tool = PKEraserTool(.vector)
        }
        // A finger erases as it drags (`events.drag`), with `Pen` picked.
        coordinator.oneFinger.isEnabled = !pen || erasing
        coordinator.eraser.isEnabled = erasing
        // Last: setting the canvas's tool turns its drawing back on.
        canvas.drawingGestureRecognizer.isEnabled = draws && !erasing
    }

    @MainActor
    final class Coordinator: NSObject, PKCanvasViewDelegate, UIGestureRecognizerDelegate, UIPencilInteractionDelegate {
        var events: Events
        var pen = false
        var erasing = false
        var draws = false
        let oneFinger = UIPanGestureRecognizer()
        let twoFingers = UIPanGestureRecognizer()
        let pinch = UIPinchGestureRecognizer()
        let tap = UITapGestureRecognizer()
        let doubleTap = UITapGestureRecognizer()
        let longPress = UILongPressGestureRecognizer()
        let eraser = UIPanGestureRecognizer()
        private weak var canvas: PKCanvasView?
        /// Where one finger came down, and where its drag began.
        private var touchedDown: CGPoint?
        private var dragStart: CGPoint = .zero
        /// The viewport and the fingers' middle as two fingers came down,
        /// and how far they've pinched and moved since.
        private var twoStart: (viewport: BoardViewport, centre: CGPoint)?
        private var scale: CGFloat = 1
        private var moved: CGPoint = .zero
        private var erased: [CGPoint] = []
        /// The canvas is being cleared by this, not drawn on.
        private var clearing = false
        /// A stroke two fingers broke into is dropped.
        private var dropStroke = false

        init(_ events: Events) {
            self.events = events
        }

        func attach(to canvas: PKCanvasView) {
            self.canvas = canvas
            let fingers = [NSNumber(value: UITouch.TouchType.direct.rawValue)]
            oneFinger.minimumNumberOfTouches = 1
            oneFinger.maximumNumberOfTouches = 1
            oneFinger.addTarget(self, action: #selector(dragged))
            twoFingers.minimumNumberOfTouches = 2
            twoFingers.maximumNumberOfTouches = 2
            twoFingers.addTarget(self, action: #selector(twoMoved))
            pinch.addTarget(self, action: #selector(twoMoved))
            tap.addTarget(self, action: #selector(tapped))
            doubleTap.numberOfTapsRequired = 2
            doubleTap.addTarget(self, action: #selector(doubleTapped))
            longPress.minimumPressDuration = 0.5
            longPress.addTarget(self, action: #selector(pressed))
            eraser.maximumNumberOfTouches = 1
            eraser.allowedTouchTypes = [NSNumber(value: UITouch.TouchType.pencil.rawValue)]
            eraser.addTarget(self, action: #selector(erasing(_:)))
            for recognizer in [oneFinger, twoFingers, pinch, tap, doubleTap, longPress] {
                recognizer.allowedTouchTypes = fingers
                recognizer.delegate = self
                canvas.addGestureRecognizer(recognizer)
            }
            eraser.delegate = self
            eraser.isEnabled = false
            canvas.addGestureRecognizer(eraser)
            let pencil = UIPencilInteraction()
            pencil.delegate = self
            canvas.addInteraction(pencil)
        }

        // MARK: One finger

        @objc private func tapped(_ recognizer: UITapGestureRecognizer) {
            events.tap(recognizer.location(in: recognizer.view))
        }

        @objc private func doubleTapped(_ recognizer: UITapGestureRecognizer) {
            events.doubleTap(recognizer.location(in: recognizer.view))
        }

        @objc private func pressed(_ recognizer: UILongPressGestureRecognizer) {
            guard recognizer.state == .began else { return }
            events.longPress(recognizer.location(in: recognizer.view))
        }

        @objc private func dragged(_ recognizer: UIPanGestureRecognizer) {
            let at = recognizer.location(in: recognizer.view)
            switch recognizer.state {
            case .began:
                // Where the finger came down, before the pan's slop: the
                // pan's translation starts after it.
                dragStart = touchedDown ?? at
                events.drag(.began, dragStart, at)
            case .changed:
                events.drag(.changed, dragStart, at)
            case .ended:
                events.drag(.ended, dragStart, at)
            default:
                events.drag(.cancelled, dragStart, at)
            }
        }

        // MARK: Two fingers (MOB-220)

        /// A pinch zooms about where the fingers came down, within the Mac's
        /// range; a two-finger drag pans; both at once do both.
        @objc private func twoMoved(_ recognizer: UIGestureRecognizer) {
            guard let view = recognizer.view else { return }
            let active = [twoFingers, pinch].filter { [.began, .changed].contains($0.state) }
            if active.isEmpty {
                twoStart = nil
                return
            }
            if twoStart == nil {
                // A finger that came down first and began a drag gives way.
                if [.began, .changed].contains(oneFinger.state) {
                    oneFinger.isEnabled = false
                    oneFinger.isEnabled = !pen
                }
                twoStart = (events.viewport(), recognizer.location(in: view))
                scale = 1
                moved = .zero
                // Two fingers on the board aren't ink: a stroke the first
                // began is dropped.
                if pen, let canvas {
                    dropStroke = true
                    canvas.drawingGestureRecognizer.isEnabled = false
                    canvas.drawingGestureRecognizer.isEnabled = true
                    clear(canvas)
                }
            }
            guard let (start, centre) = twoStart else { return }
            // One of the two can end before the other: what it did stays.
            if active.contains(pinch) {
                scale = pinch.scale
            }
            if active.contains(twoFingers) {
                moved = twoFingers.translation(in: view)
            }
            let zoom = min(max(start.zoom * scale, events.zoomRange.lowerBound), events.zoomRange.upperBound)
            // The board point under the fingers stays under them.
            let x = centre.x + moved.x - (centre.x - start.x) / start.zoom * zoom
            let y = centre.y + moved.y - (centre.y - start.y) / start.zoom * zoom
            events.setViewport(BoardViewport(x: x, y: y, zoom: zoom))
        }

        // MARK: The eraser (MOB-231)

        @objc private func erasing(_ recognizer: UIPanGestureRecognizer) {
            let at = recognizer.location(in: recognizer.view)
            switch recognizer.state {
            case .began:
                erased = [at]
                events.erase(erased, false)
            case .changed:
                erased.append(at)
                events.erase(erased, false)
            default:
                erased.append(at)
                events.erase(erased, true)
                erased = []
            }
        }

        nonisolated func pencilInteraction(_ interaction: UIPencilInteraction, didReceiveTap tap: UIPencilInteraction.Tap) {
            MainActor.assumeIsolated {
                if UIPencilInteraction.preferredTapAction != .ignore {
                    events.toggleEraser()
                }
            }
        }

        nonisolated func pencilInteraction(
            _ interaction: UIPencilInteraction, didReceiveSqueeze squeeze: UIPencilInteraction.Squeeze
        ) {
            MainActor.assumeIsolated {
                if squeeze.phase == .ended, UIPencilInteraction.preferredSqueezeAction != .ignore {
                    events.toggleEraser()
                }
            }
        }

        // MARK: Strokes (MOB-232)

        nonisolated func canvasViewDrawingDidChange(_ canvasView: PKCanvasView) {
            MainActor.assumeIsolated {
                guard !clearing, !canvasView.drawing.strokes.isEmpty else { return }
                let strokes = canvasView.drawing.strokes
                clear(canvasView)
                if dropStroke {
                    dropStroke = false
                    return
                }
                let viewport = events.viewport()
                for stroke in strokes {
                    events.stroke(InkCapture.points(of: stroke, viewport: viewport), viewport)
                }
            }
        }

        nonisolated func canvasViewDidBeginUsingTool(_ canvasView: PKCanvasView) {
            MainActor.assumeIsolated {
                if twoStart == nil {
                    dropStroke = false
                }
            }
        }

        private func clear(_ canvas: PKCanvasView) {
            clearing = true
            canvas.drawing = PKDrawing()
            clearing = false
        }

        // MARK: Which gestures go together

        nonisolated func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
            MainActor.assumeIsolated {
                if gestureRecognizer == oneFinger {
                    touchedDown = touch.location(in: gestureRecognizer.view)
                }
                return true
            }
        }

        nonisolated func gestureRecognizer(
            _ gestureRecognizer: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer
        ) -> Bool {
            MainActor.assumeIsolated {
                // Two fingers go together, and take over from one that came
                // down first (MOB-220).
                let two: [UIGestureRecognizer] = [twoFingers, pinch]
                let moving: [UIGestureRecognizer] = [twoFingers, pinch, oneFinger]
                if moving.contains(gestureRecognizer), moving.contains(other),
                    two.contains(gestureRecognizer) || two.contains(other)
                {
                    return true
                }
                // Pencil draws while fingers move things and the board
                // (MOB-230), and two fingers pan over a finger's stroke.
                if let canvas, other == canvas.drawingGestureRecognizer || gestureRecognizer == canvas.drawingGestureRecognizer {
                    return true
                }
                return false
            }
        }
    }
}

/// A PencilKit stroke as the board's ink (MOB-232): the points along its
/// path in board units, as the Mac's pen takes them (every 1.5 screen
/// points, `MIN_STEP_PX`), for Rust to simplify and keep as the Mac does.
/// A finger's stroke and Pencil's give the same ink: the board's has one
/// width, whatever the pressure.
enum InkCapture {
    /// How far apart on screen the points are taken (`ink_draw::MIN_STEP_PX`).
    static let step: CGFloat = 1.5

    static func points(of stroke: PKStroke, viewport: BoardViewport) -> [Double] {
        stroke.path.interpolatedPoints(by: .distance(step)).flatMap { point -> [Double] in
            let at = point.location.applying(stroke.transform)
            return [(at.x - viewport.x) / viewport.zoom, (at.y - viewport.y) / viewport.zoom]
        }
    }

    /// How thick the pen draws on screen while a stroke is drawn: the
    /// board's pen width (`PEN_WIDTH`, 3) at the stroke's size
    /// (`size_at`, ⅟zoom within 0.5…4), at the zoom.
    static func screenWidth(zoom: Double) -> CGFloat {
        3 * min(max(1 / zoom, 0.5), 4) * zoom
    }
}


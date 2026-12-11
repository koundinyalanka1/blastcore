import AVFoundation
import CoreVideo
import Flutter
import GameController
import UIKit

// Player C API (include/sega_player.h), linked from Blastcore.xcframework.
typealias PresentCallback = @convention(c) (UnsafeMutableRawPointer?, UInt32, UInt32) -> Void
@_silgen_name("smp_set_present_callback")
func smp_set_present_callback(_ p: UnsafeMutableRawPointer?, _ cb: PresentCallback?, _ user: UnsafeMutableRawPointer?)
@_silgen_name("smp_copy_frame")
func smp_copy_frame(_ p: UnsafeMutableRawPointer?, _ dst: UnsafeMutableRawPointer?, _ size: Int, _ pitch: Int, _ format: UInt32) -> UInt64
@_silgen_name("smp_read_audio")
func smp_read_audio(_ p: UnsafeMutableRawPointer?, _ out: UnsafeMutablePointer<Int16>?, _ frames: Int) -> Int
@_silgen_name("smp_set_audio_rate")
func smp_set_audio_rate(_ p: UnsafeMutableRawPointer?, _ rate: UInt32)
@_silgen_name("smp_set_buttons")
func smp_set_buttons(_ p: UnsafeMutableRawPointer?, _ user: UInt32, _ mask: UInt32)
@_silgen_name("sega_keep_symbols")
func sega_keep_symbols() -> UnsafeMutableRawPointer?

private let formatBGRA: UInt32 = 1

/// Frames from the player's presenter thread are copied into IOSurface-backed
/// (Metal-compatible) pixel buffers that Flutter composites on the GPU.
final class SegaTexture: NSObject, FlutterTexture {
  let player: UnsafeMutableRawPointer
  weak var registry: FlutterTextureRegistry?
  var id: Int64 = 0
  private var pool: CVPixelBufferPool?
  private var poolSize = (0, 0)
  private var latest: CVPixelBuffer?
  private let lock = NSLock()

  init(player: UnsafeMutableRawPointer, registry: FlutterTextureRegistry) {
    self.player = player
    self.registry = registry
  }

  func copyPixelBuffer() -> Unmanaged<CVPixelBuffer>? {
    lock.lock()
    defer { lock.unlock() }
    return latest.map { Unmanaged.passRetained($0) }
  }

  func present(width: Int, height: Int) {
    if poolSize != (width, height) {
      let attrs: [String: Any] = [
        kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
        kCVPixelBufferWidthKey as String: width,
        kCVPixelBufferHeightKey as String: height,
        kCVPixelBufferMetalCompatibilityKey as String: true,
        kCVPixelBufferIOSurfacePropertiesKey as String: [String: Any](),
      ]
      pool = nil
      CVPixelBufferPoolCreate(nil, nil, attrs as CFDictionary, &pool)
      poolSize = (width, height)
    }
    guard let pool = pool else { return }
    var buffer: CVPixelBuffer?
    guard CVPixelBufferPoolCreatePixelBuffer(nil, pool, &buffer) == kCVReturnSuccess, let buf = buffer else { return }
    CVPixelBufferLockBaseAddress(buf, [])
    let pitch = CVPixelBufferGetBytesPerRow(buf)
    let copied = smp_copy_frame(player, CVPixelBufferGetBaseAddress(buf), pitch * height, pitch, formatBGRA)
    CVPixelBufferUnlockBaseAddress(buf, [])
    guard copied != 0 else { return }
    lock.lock()
    latest = buf
    lock.unlock()
    let id = self.id
    DispatchQueue.main.async { [weak self] in self?.registry?.textureFrameAvailable(id) }
  }
}

/// AVAudioEngine source node pulling resampled PCM from the player. The
/// system stops the engine when another app interrupts the audio session (a
/// call, Siri, an alarm), when the output route or its format changes
/// (headphones, Bluetooth, AirPlay) and when the media services restart; the
/// engine then starts again at the output's current rate, as Android reopens
/// its stream. After an interruption the system does not ask to resume from,
/// it starts when the app is next active.
final class SegaAudio {
  let player: UnsafeMutableRawPointer
  private var engine = AVAudioEngine()
  private var source: AVAudioSourceNode?
  private var scratch = [Int16](repeating: 0, count: 8192)
  private var observers: [NSObjectProtocol] = []
  private var stopped = false

  init(player: UnsafeMutableRawPointer) {
    self.player = player
    let nc = NotificationCenter.default
    let session = AVAudioSession.sharedInstance()
    observers.append(nc.addObserver(forName: AVAudioSession.interruptionNotification, object: session, queue: .main) { [weak self] n in
      guard let info = n.userInfo,
        let type = (info[AVAudioSessionInterruptionTypeKey] as? UInt).flatMap(AVAudioSession.InterruptionType.init(rawValue:)),
        type == .ended
      else { return }
      let options = AVAudioSession.InterruptionOptions(rawValue: info[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0)
      if options.contains(.shouldResume) { self?.resume() }
    })
    observers.append(nc.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
      self?.resume()
    })
    observers.append(nc.addObserver(forName: .AVAudioEngineConfigurationChange, object: nil, queue: .main) { [weak self] n in
      guard let self = self, (n.object as? AVAudioEngine) === self.engine else { return }
      self.start()
    })
    observers.append(nc.addObserver(forName: AVAudioSession.mediaServicesWereResetNotification, object: session, queue: .main) { [weak self] _ in
      // Every audio object is invalid now: start over with a new engine.
      guard let self = self, !self.stopped else { return }
      self.source = nil
      self.engine = AVAudioEngine()
      self.start()
    })
    start()
  }

  /// Start the engine if the system stopped it.
  private func resume() {
    if !stopped && !engine.isRunning { start() }
  }

  /// Connect a source node at the output's current rate and start the engine.
  @discardableResult
  private func start() -> Bool {
    guard !stopped else { return false }
    let session = AVAudioSession.sharedInstance()
    try? session.setCategory(.playback, mode: .default)
    try? session.setActive(true)
    engine.stop()
    if let old = source {
      engine.detach(old)
      source = nil
    }
    let rate = engine.outputNode.outputFormat(forBus: 0).sampleRate
    guard rate > 0, let format = AVAudioFormat(standardFormatWithSampleRate: rate, channels: 2) else { return false }
    smp_set_audio_rate(player, UInt32(rate))
    let node = AVAudioSourceNode(format: format) { [unowned self] _, _, frameCount, list -> OSStatus in
      self.render(Int(frameCount), list)
      return noErr
    }
    engine.attach(node)
    engine.connect(node, to: engine.mainMixerNode, format: format)
    source = node
    do {
      try engine.start()
      return true
    } catch {
      return false
    }
  }

  /// Fill all `frames`, a scratch buffer at a time; what the player cannot
  /// supply is silence.
  private func render(_ frames: Int, _ list: UnsafeMutablePointer<AudioBufferList>) {
    let bufs = UnsafeMutableAudioBufferListPointer(list)
    scratch.withUnsafeMutableBufferPointer { s in
      var done = 0
      while done < frames {
        let n = min(frames - done, s.count / 2)
        let got = max(0, min(smp_read_audio(player, s.baseAddress, n), n))
        for i in (got * 2)..<(n * 2) { s[i] = 0 }
        for (ch, b) in bufs.enumerated() where ch < 2 {
          guard let data = b.mData else { continue }
          let out = data.assumingMemoryBound(to: Float.self)
          for i in 0..<n { out[done + i] = Float(s[i * 2 + ch]) / 32768 }
        }
        done += n
      }
    }
  }

  func stop() {
    stopped = true
    observers.forEach(NotificationCenter.default.removeObserver)
    observers.removeAll()
    engine.stop()
    smp_set_audio_rate(player, 0)
  }
}

/// MFi/Xbox/PlayStation controllers, each taking the next free player slot.
final class SegaControllers {
  let player: UnsafeMutableRawPointer
  let first: Int
  private var slots: [ObjectIdentifier: (Int, String)] = [:]
  private var observers: [NSObjectProtocol] = []

  init(player: UnsafeMutableRawPointer, first: Int) {
    self.player = player
    self.first = first
    let nc = NotificationCenter.default
    observers.append(nc.addObserver(forName: .GCControllerDidConnect, object: nil, queue: .main) { [weak self] n in
      if let c = n.object as? GCController { self?.attach(c) }
    })
    observers.append(nc.addObserver(forName: .GCControllerDidDisconnect, object: nil, queue: .main) { [weak self] n in
      if let c = n.object as? GCController { self?.detach(c) }
    })
    GCController.controllers().forEach(attach)
  }

  var assigned: [Int: String] { Dictionary(uniqueKeysWithValues: slots.values.map { ($0.0, $0.1) }) }

  private func attach(_ c: GCController) {
    guard let pad = c.extendedGamepad, slots[ObjectIdentifier(c)] == nil else { return }
    let used = Set(slots.values.map { $0.0 })
    guard let user = (first..<8).first(where: { !used.contains($0) }) else { return }
    slots[ObjectIdentifier(c)] = (user, c.vendorName ?? "Controller")
    pad.valueChangedHandler = { [weak self] g, _ in
      guard let self = self else { return }
      var m: UInt32 = 0
      let stick = g.leftThumbstick
      if g.dpad.up.isPressed || stick.yAxis.value > 0.5 { m |= 0x001 }
      if g.dpad.down.isPressed || stick.yAxis.value < -0.5 { m |= 0x002 }
      if g.dpad.left.isPressed || stick.xAxis.value < -0.5 { m |= 0x004 }
      if g.dpad.right.isPressed || stick.xAxis.value > 0.5 { m |= 0x008 }
      if g.buttonX.isPressed { m |= 0x040 }  // A
      if g.buttonA.isPressed { m |= 0x010 }  // B
      if g.buttonB.isPressed { m |= 0x020 }  // C
      if g.leftShoulder.isPressed { m |= 0x400 }  // X
      if g.buttonY.isPressed { m |= 0x200 }  // Y
      if g.rightShoulder.isPressed { m |= 0x100 }  // Z
      if g.buttonMenu.isPressed { m |= 0x080 }  // Start
      if g.buttonOptions?.isPressed == true { m |= 0x800 }  // Mode
      smp_set_buttons(self.player, UInt32(user), m)
    }
  }

  private func detach(_ c: GCController) {
    if let (user, _) = slots.removeValue(forKey: ObjectIdentifier(c)) {
      smp_set_buttons(player, UInt32(user), 0)
    }
  }

  func close() {
    observers.forEach(NotificationCenter.default.removeObserver)
    for c in GCController.controllers() { c.extendedGamepad?.valueChangedHandler = nil }
    for (user, _) in slots.values { smp_set_buttons(player, UInt32(user), 0) }
    slots.removeAll()
  }
}

private let presentTrampoline: PresentCallback = { user, w, h in
  guard let user = user else { return }
  Unmanaged<SegaTexture>.fromOpaque(user).takeUnretainedValue().present(width: Int(w), height: Int(h))
}

public class BlastcorePlugin: NSObject, FlutterPlugin {
  private let textures: FlutterTextureRegistry
  private var views: [Int64: SegaTexture] = [:]
  private var audio: [Int: SegaAudio] = [:]
  private var inputs: [Int: SegaControllers] = [:]

  init(textures: FlutterTextureRegistry) {
    self.textures = textures
    _ = sega_keep_symbols()
  }

  public static func register(with registrar: FlutterPluginRegistrar) {
    let channel = FlutterMethodChannel(name: "blastcore", binaryMessenger: registrar.messenger())
    registrar.addMethodCallDelegate(BlastcorePlugin(textures: registrar.textures()), channel: channel)
  }

  public func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any] ?? [:]
    let address = (args["player"] as? NSNumber)?.intValue ?? 0
    let player = UnsafeMutableRawPointer(bitPattern: address)
    switch call.method {
    case "attach":
      guard let player = player else { return result(FlutterError(code: "args", message: "player", details: nil)) }
      let t = SegaTexture(player: player, registry: textures)
      t.id = textures.register(t)
      views[t.id] = t
      smp_set_present_callback(player, presentTrampoline, Unmanaged.passUnretained(t).toOpaque())
      result(t.id)
    case "resize":
      result(nil)  // Pixel buffers follow the frame size automatically.
    case "detach":
      if let id = (args["texture"] as? NSNumber)?.int64Value, let t = views.removeValue(forKey: id) {
        smp_set_present_callback(t.player, nil, nil)
        textures.unregisterTexture(id)
      }
      result(nil)
    case "audioStart":
      if let player = player, audio[address] == nil { audio[address] = SegaAudio(player: player) }
      result(nil)
    case "audioStop":
      audio.removeValue(forKey: address)?.stop()
      result(nil)
    case "bindInput":
      guard let player = player else { return result(nil) }
      inputs.removeValue(forKey: address)?.close()
      inputs[address] = SegaControllers(player: player, first: (args["first"] as? Int) ?? 0)
      result(nil)
    case "unbindInput":
      inputs.removeValue(forKey: address)?.close()
      result(nil)
    case "controllers":
      result(inputs[address]?.assigned.reduce(into: [NSNumber: String]()) { $0[NSNumber(value: $1.key)] = $1.value } ?? [:])
    default:
      result(FlutterMethodNotImplemented)
    }
  }
}

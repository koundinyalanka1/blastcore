# Native code comes from tool/build_ios.sh (run on macOS), which packs the
# Rust player and the rcheevos glue into Frameworks/Blastcore.xcframework.
Pod::Spec.new do |s|
  s.name             = 'blastcore'
  s.version          = '0.1.0'
  s.summary          = 'Sega 8/16-bit and Sega CD emulation with RetroAchievements.'
  s.homepage         = 'https://github.com/koundinyalanka1/blastcore'
  s.license          = { :file => '../LICENSE' }
  s.author           = { 'Blastcore' => 'noreply@example.com' }
  s.source           = { :path => '.' }
  s.source_files     = 'Classes/**/*.{swift,c}'
  s.vendored_frameworks = 'Frameworks/Blastcore.xcframework'
  s.frameworks       = 'AVFoundation', 'CoreVideo', 'GameController'
  s.dependency 'Flutter'
  s.platform = :ios, '13.0'
  s.swift_version = '5.0'
  s.pod_target_xcconfig = { 'DEFINES_MODULE' => 'YES', 'EXCLUDED_ARCHS[sdk=iphonesimulator*]' => 'i386' }
  # Dart looks symbols up with DynamicLibrary.process(); keep them exported.
  s.user_target_xcconfig = { 'STRIP_STYLE' => 'non-global' }
end

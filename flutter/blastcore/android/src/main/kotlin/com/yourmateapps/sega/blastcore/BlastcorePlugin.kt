package com.yourmateapps.sega.blastcore

import android.app.Activity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.Surface
import android.view.Window
import io.flutter.embedding.engine.plugins.FlutterPlugin
import io.flutter.embedding.engine.plugins.activity.ActivityAware
import io.flutter.embedding.engine.plugins.activity.ActivityPluginBinding
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import io.flutter.view.TextureRegistry

/**
 * Hosts a player's video in a Flutter texture (GPU-composited SurfaceProducer)
 * and its audio in an AAudio stream. The player itself is created and driven
 * from Dart through dart:ffi; this plugin only receives its native handle.
 */
class BlastcorePlugin : FlutterPlugin, ActivityAware, MethodChannel.MethodCallHandler {
    private lateinit var channel: MethodChannel
    private lateinit var textures: TextureRegistry
    private val views = HashMap<Long, View>()
    private val audio = HashMap<Long, Long>()
    private val inputs = HashMap<Long, SegaInput>()
    private var activity: Activity? = null
    private var original: Window.Callback? = null

    /** Sees controller events before Flutter so bound devices reach players directly. */
    private inner class InputCallback(private val base: Window.Callback) : Window.Callback by base {
        override fun dispatchKeyEvent(e: KeyEvent): Boolean =
            inputs.values.any { it.key(e) } || base.dispatchKeyEvent(e)

        override fun dispatchGenericMotionEvent(e: MotionEvent): Boolean =
            inputs.values.any { it.motion(e) } || base.dispatchGenericMotionEvent(e)
    }

    override fun onAttachedToActivity(binding: ActivityPluginBinding) {
        val window = binding.activity.window
        activity = binding.activity
        original = window.callback
        window.callback = InputCallback(window.callback)
    }

    override fun onDetachedFromActivity() {
        original?.let { activity?.window?.callback = it }
        activity = null
        original = null
    }

    override fun onReattachedToActivityForConfigChanges(binding: ActivityPluginBinding) =
        onAttachedToActivity(binding)

    override fun onDetachedFromActivityForConfigChanges() = onDetachedFromActivity()

    private class View(val producer: TextureRegistry.SurfaceProducer, var handle: Long = 0)

    override fun onAttachedToEngine(binding: FlutterPlugin.FlutterPluginBinding) {
        textures = binding.textureRegistry
        channel = MethodChannel(binding.binaryMessenger, "blastcore")
        channel.setMethodCallHandler(this)
    }

    override fun onDetachedFromEngine(binding: FlutterPlugin.FlutterPluginBinding) {
        channel.setMethodCallHandler(null)
        views.values.forEach { nativeDetach(it.handle); it.producer.release() }
        views.clear()
        audio.values.forEach { nativeAudioStop(it) }
        audio.clear()
        inputs.values.forEach { it.close() }
        inputs.clear()
    }

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        val player = call.argument<Number>("player")?.toLong() ?: 0L
        when (call.method) {
            "attach" -> {
                val producer = textures.createSurfaceProducer()
                producer.setSize(call.argument<Int>("width") ?: 320, call.argument<Int>("height") ?: 224)
                val view = View(producer)
                producer.setCallback(object : TextureRegistry.SurfaceProducer.Callback {
                    override fun onSurfaceAvailable() = nativeSetSurface(view.handle, producer.surface)
                    override fun onSurfaceCleanup() = nativeSetSurface(view.handle, null)
                })
                view.handle = nativeAttach(player, producer.surface)
                views[producer.id()] = view
                result.success(producer.id())
            }
            "resize" -> {
                val view = views[call.argument<Number>("texture")!!.toLong()]
                if (view != null) {
                    view.producer.setSize(call.argument<Int>("width")!!, call.argument<Int>("height")!!)
                    nativeSetSurface(view.handle, view.producer.surface)
                }
                result.success(null)
            }
            "detach" -> {
                views.remove(call.argument<Number>("texture")!!.toLong())?.let {
                    nativeDetach(it.handle)
                    it.producer.release()
                }
                result.success(null)
            }
            "bindInput" -> {
                val ctx = activity
                if (ctx == null) {
                    result.error("no_activity", "controllers need an attached activity", null)
                    return
                }
                inputs.remove(player)?.close()
                inputs[player] = SegaInput(ctx, player, call.argument<Int>("first") ?: 0)
                result.success(null)
            }
            "unbindInput" -> {
                inputs.remove(player)?.close()
                result.success(null)
            }
            "controllers" -> result.success(inputs[player]?.controllers() ?: emptyMap<Int, String>())
            "audioStart" -> {
                if (!audio.containsKey(player)) audio[player] = nativeAudioStart(player)
                result.success(null)
            }
            "audioStop" -> {
                audio.remove(player)?.let { nativeAudioStop(it) }
                result.success(null)
            }
            else -> result.notImplemented()
        }
    }

    companion object {
        init {
            System.loadLibrary("sega_host")
        }

        @JvmStatic external fun nativeAttach(player: Long, surface: Surface?): Long
        @JvmStatic external fun nativeSetSurface(handle: Long, surface: Surface?)
        @JvmStatic external fun nativeDetach(handle: Long)
        @JvmStatic external fun nativeAudioStart(player: Long): Long
        @JvmStatic external fun nativeAudioStop(handle: Long)
        @JvmStatic external fun nativeSetButtons(player: Long, user: Int, mask: Int)
    }
}

package com.yourmateapps.sega.blastcore

import android.content.Context
import android.hardware.input.InputManager
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent

/**
 * Routes game controllers and TV remotes to emulated players: each device
 * takes the next free player slot the first time it is used, and its state
 * goes straight to the native player from the UI thread (no Dart hop).
 */
class SegaInput(context: Context, private val player: Long, private val first: Int) :
    InputManager.InputDeviceListener {
    private val input = context.getSystemService(Context.INPUT_SERVICE) as InputManager
    private val slots = LinkedHashMap<Int, Int>()
    private val names = HashMap<Int, String>()
    private val keys = HashMap<Int, Int>()
    private val axes = HashMap<Int, Int>()

    init {
        input.registerInputDeviceListener(this, null)
    }

    fun close() {
        input.unregisterInputDeviceListener(this)
        slots.values.forEach { BlastcorePlugin.nativeSetButtons(player, it, 0) }
        slots.clear()
    }

    fun controllers(): Map<Int, String> = slots.entries.associate { it.value to (names[it.key] ?: "") }

    fun key(e: KeyEvent): Boolean {
        val bit = KEYS[e.keyCode] ?: return false
        if (!isController(e.device)) return false
        val user = slot(e.device) ?: return false
        val old = keys[e.deviceId] ?: 0
        keys[e.deviceId] = when (e.action) {
            KeyEvent.ACTION_DOWN -> old or bit
            KeyEvent.ACTION_UP -> old and bit.inv()
            else -> old
        }
        send(e.deviceId, user)
        return true
    }

    fun motion(e: MotionEvent): Boolean {
        if (e.source and InputDevice.SOURCE_JOYSTICK != InputDevice.SOURCE_JOYSTICK ||
            e.action != MotionEvent.ACTION_MOVE
        ) return false
        val user = slot(e.device) ?: return false
        val x = e.getAxisValue(MotionEvent.AXIS_HAT_X) + e.getAxisValue(MotionEvent.AXIS_X)
        val y = e.getAxisValue(MotionEvent.AXIS_HAT_Y) + e.getAxisValue(MotionEvent.AXIS_Y)
        var m = 0
        if (y < -0.5f) m = m or UP
        if (y > 0.5f) m = m or DOWN
        if (x < -0.5f) m = m or LEFT
        if (x > 0.5f) m = m or RIGHT
        axes[e.deviceId] = m
        send(e.deviceId, user)
        return true
    }

    private fun send(id: Int, user: Int) =
        BlastcorePlugin.nativeSetButtons(player, user, (keys[id] ?: 0) or (axes[id] ?: 0))

    private fun slot(device: InputDevice?): Int? {
        device ?: return null
        slots[device.id]?.let { return it }
        val user = (first until 8).firstOrNull { it !in slots.values } ?: return null
        slots[device.id] = user
        names[device.id] = device.name
        return user
    }

    override fun onInputDeviceAdded(id: Int) {}
    override fun onInputDeviceChanged(id: Int) {}
    override fun onInputDeviceRemoved(id: Int) {
        slots.remove(id)?.let { BlastcorePlugin.nativeSetButtons(player, it, 0) }
        keys.remove(id)
        axes.remove(id)
    }

    companion object {
        const val UP = 0x001
        const val DOWN = 0x002
        const val LEFT = 0x004
        const val RIGHT = 0x008
        val KEYS = mapOf(
            KeyEvent.KEYCODE_DPAD_UP to UP,
            KeyEvent.KEYCODE_DPAD_DOWN to DOWN,
            KeyEvent.KEYCODE_DPAD_LEFT to LEFT,
            KeyEvent.KEYCODE_DPAD_RIGHT to RIGHT,
            KeyEvent.KEYCODE_BUTTON_X to 0x040, // A
            KeyEvent.KEYCODE_BUTTON_A to 0x010, // B
            KeyEvent.KEYCODE_DPAD_CENTER to 0x010,
            KeyEvent.KEYCODE_BUTTON_B to 0x020, // C
            KeyEvent.KEYCODE_BUTTON_L1 to 0x400, // X
            KeyEvent.KEYCODE_BUTTON_Y to 0x200, // Y
            KeyEvent.KEYCODE_BUTTON_R1 to 0x100, // Z
            KeyEvent.KEYCODE_BUTTON_START to 0x080,
            KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE to 0x080,
            KeyEvent.KEYCODE_BUTTON_SELECT to 0x800, // Mode
        )

        fun isController(d: InputDevice?): Boolean {
            d ?: return false
            val s = d.sources
            val pad = s and InputDevice.SOURCE_GAMEPAD == InputDevice.SOURCE_GAMEPAD ||
                s and InputDevice.SOURCE_JOYSTICK == InputDevice.SOURCE_JOYSTICK
            // TV remotes are D-pad devices without a full keyboard.
            val remote = s and InputDevice.SOURCE_DPAD == InputDevice.SOURCE_DPAD &&
                d.keyboardType != InputDevice.KEYBOARD_TYPE_ALPHABETIC
            return !d.isVirtual && (pad || remote)
        }
    }
}

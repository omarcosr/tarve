//! Android's controller key codes and input sources (`KeyEvent`, `InputDevice`) and whose D-pad
//! keys focus navigation takes: apart from the activity's input (android.rs), so that they build
//! and their tests run on every platform.

use crate::pad::button;

pub const SOURCE_GAMEPAD: i32 = 0x0000_0401;
pub const SOURCE_JOYSTICK: i32 = 0x0100_0010;

/// The standard button of an Android key code (`KeyEvent.KEYCODE_*`).
pub fn standard_button(key_code: i32) -> Option<usize> {
    Some(match key_code {
        96 => button::A,               // BUTTON_A
        97 => button::B,               // BUTTON_B
        99 => button::X,               // BUTTON_X
        100 => button::Y,              // BUTTON_Y
        102 => button::LEFT_SHOULDER,  // BUTTON_L1
        103 => button::RIGHT_SHOULDER, // BUTTON_R1
        104 => button::LEFT_TRIGGER,   // BUTTON_L2
        105 => button::RIGHT_TRIGGER,  // BUTTON_R2
        109 => button::BACK,           // BUTTON_SELECT
        4 => button::BACK,             // BACK, which some controllers send for Select
        108 => button::START,          // BUTTON_START
        106 => button::LEFT_STICK,     // BUTTON_THUMBL
        107 => button::RIGHT_STICK,    // BUTTON_THUMBR
        19 => button::DPAD_UP,         // DPAD_UP
        20 => button::DPAD_DOWN,       // DPAD_DOWN
        21 => button::DPAD_LEFT,       // DPAD_LEFT
        22 => button::DPAD_RIGHT,      // DPAD_RIGHT
        110 => button::GUIDE,          // BUTTON_MODE
        _ => return None,
    })
}

pub fn is_controller(source: i32) -> bool {
    source & SOURCE_GAMEPAD == SOURCE_GAMEPAD || source & SOURCE_JOYSTICK == SOURCE_JOYSTICK
}

/// The controllers whose D-pad keys are this library's alone while focus navigation follows
/// them (`gamepad_take_dpad_keys`): the activity also hands those keys to the app as arrow keys,
/// which would move focus a second time. Other controllers' still reach the app.
#[derive(Debug, Default)]
pub struct DpadKeys {
    every: bool,
    pads: Vec<u32>,
}

impl DpadKeys {
    /// Takes (or gives back) pad `id`'s D-pad keys; id 0: every controller's, those that
    /// connect later too.
    pub fn set(&mut self, id: u32, take: bool) {
        if id == 0 {
            self.every = take;
        } else if !take {
            self.pads.retain(|&pad| pad != id);
        } else if !self.pads.contains(&id) {
            self.pads.push(id);
        }
    }

    /// Whether key `key_code` of pad `id` is taken.
    pub fn takes(&self, id: u32, key_code: i32) -> bool {
        (19..=22).contains(&key_code) && (self.every || self.pads.contains(&id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_android_key_codes_to_standard_buttons() {
        assert_eq!(standard_button(96), Some(button::A));
        assert_eq!(standard_button(22), Some(button::DPAD_RIGHT));
        assert_eq!(standard_button(110), Some(button::GUIDE));
        assert_eq!(standard_button(29), None);
        assert!(is_controller(SOURCE_GAMEPAD | 0x0000_0101));
        assert!(is_controller(SOURCE_JOYSTICK));
        assert!(
            !is_controller(0x0000_0201),
            "a D-pad alone (a TV remote) is no controller"
        );
        assert!(!is_controller(0x0000_0101), "keyboard");
    }

    #[test]
    fn takes_only_the_followed_pads_d_pad_keys() {
        let (dpad_right, button_a) = (22, 96);
        let mut keys = DpadKeys::default();
        assert!(
            !keys.takes(1, dpad_right),
            "nothing taken until focus navigation runs"
        );
        keys.set(1, true);
        assert!(keys.takes(1, dpad_right));
        assert!(
            !keys.takes(1, button_a),
            "only the D-pad: other buttons are no arrow keys"
        );
        assert!(
            !keys.takes(2, dpad_right),
            "another controller's D-pad still reaches the app"
        );
        keys.set(0, true);
        assert!(
            keys.takes(2, dpad_right),
            "following every pad takes them all"
        );
        keys.set(0, false);
        keys.set(1, false);
        assert!(!keys.takes(1, dpad_right));
    }
}

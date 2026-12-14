#pragma once

#include <stdbool.h>

#ifdef __cplusplus
extern "C" {
#endif

enum {
    ITF_NUM_GAMEPAD = 0,
    ITF_NUM_AUDIO_SPK_CONTROL,
    ITF_NUM_AUDIO_SPK_STREAMING,
    ITF_NUM_AUDIO_MIC_CONTROL,
    ITF_NUM_AUDIO_MIC_STREAMING,
    ITF_NUM_TOTAL
};

#define ITF_NUM_HID                 ITF_NUM_GAMEPAD
#define ITF_NUM_DS4_VENDOR_HID      5
#define ITF_NUM_TOTAL_DS4_SINGLE    6
#define ITF_NUM_HID_P2              5
#define ITF_NUM_TOTAL_DS4_DUAL      6

#define ITF_NUM_XINPUT_WINUSB       5
#define ITF_NUM_XINPUT_VENDOR_HID   6
#define ITF_NUM_TOTAL_XINPUT_SINGLE 7
#define ITF_NUM_TOTAL_XINPUT        6
#define ITF_NUM_XINPUT_P2           5
#define ITF_NUM_XINPUT_DUAL_WINUSB  6
#define ITF_NUM_TOTAL_XINPUT_DUAL   7

#define ITF_NUM_REMOTE_KBM          5
#define ITF_NUM_TOTAL_REMOTE        6

typedef enum {
    USB_GAMEPAD_MODE_DS4    = 0,
    USB_GAMEPAD_MODE_XINPUT = 1,
    USB_GAMEPAD_MODE_REMOTE = 2,
} usb_gamepad_mode_t;

void usb_descriptors_set_mode(usb_gamepad_mode_t mode);
usb_gamepad_mode_t usb_descriptors_get_mode(void);
void usb_descriptors_set_dual(bool dual);
bool usb_descriptors_is_dual(void);
void usb_bridge_notify_windows_host(void);

#ifdef __cplusplus
}
#endif

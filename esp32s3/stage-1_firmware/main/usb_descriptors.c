#include <string.h>
#include "tusb.h"
#include "uac_descriptors.h"
#include "usb_descriptors.h"

// Mode 0: Sony DualShock 4 v2 (CUH-ZCT2x) — driverless on macOS, Linux, Chrome, Steam
// Single: MI_00 -> P1 DS4 HID, MI_01/MI_03 -> UAC 2.0, MI_05 -> Always-on Vendor HID 0xFF00 (bcdDevice 0x0102)
// Dual:   MI_00 -> P1 DS4 HID, MI_01/MI_03 -> UAC 2.0, MI_05 -> P2 DS4 HID (EP 0x84 yielded to P2, bcdDevice 0x0101)
#define DS4_VID    0x054C
#define DS4_PID    0x09CC

// Mode 1: Composite XInput + 0-EP WinUSB Control + UAC 2.0
// Single: MI_00 -> xusb22.sys, MI_01/MI_03 -> usbaudio2.sys, MI_05 -> winusb.sys, MI_06 -> Always-on Vendor HID 0xFF00 (bcdDevice 0x0117)
// Dual:   MI_00 -> xusb22.sys (P1), MI_01/MI_03 -> usbaudio2.sys, MI_05 -> xusb22.sys (P2), MI_06 -> winusb.sys (bcdDevice 0x0116)
#define XINPUT_VID 0x1209
#define XINPUT_PID 0x57A1

// Mode 2: StadiaWave Remote (Vendor HID 0xFF00 + UAC 2.0, dedicated to StadiaWave Companion)
#define REMOTE_VID 0x1209
#define REMOTE_PID 0x57A2

static volatile usb_gamepad_mode_t s_gamepad_mode = USB_GAMEPAD_MODE_DS4;
static volatile bool s_dual_mode = false;

void usb_descriptors_set_mode(usb_gamepad_mode_t mode)
{
    s_gamepad_mode = mode;
}

usb_gamepad_mode_t usb_descriptors_get_mode(void)
{
    return s_gamepad_mode;
}

void usb_descriptors_set_dual(bool dual)
{
    s_dual_mode = dual;
}

bool usb_descriptors_is_dual(void)
{
    return s_dual_mode;
}

//--------------------------------------------------------------------+
// Device Descriptors
//--------------------------------------------------------------------+
static tusb_desc_device_t const desc_device_ds4 = {
    .bLength            = sizeof(tusb_desc_device_t),
    .bDescriptorType    = TUSB_DESC_DEVICE,
    .bcdUSB             = 0x0200,
    .bDeviceClass       = TUSB_CLASS_MISC,
    .bDeviceSubClass    = MISC_SUBCLASS_COMMON,
    .bDeviceProtocol    = MISC_PROTOCOL_IAD,
    .bMaxPacketSize0    = CFG_TUD_ENDPOINT0_SIZE,
    .idVendor           = DS4_VID,
    .idProduct          = DS4_PID,
    .bcdDevice          = 0x0102, // Mode 1 Single: always-on Vendor HID 0xFF00
    .iManufacturer      = 0x01,
    .iProduct           = 0x02,
    .iSerialNumber      = 0x03,
    .bNumConfigurations = 0x01
};

static tusb_desc_device_t const desc_device_ds4_dual = {
    .bLength            = sizeof(tusb_desc_device_t),
    .bDescriptorType    = TUSB_DESC_DEVICE,
    .bcdUSB             = 0x0200,
    .bDeviceClass       = TUSB_CLASS_MISC,
    .bDeviceSubClass    = MISC_SUBCLASS_COMMON,
    .bDeviceProtocol    = MISC_PROTOCOL_IAD,
    .bMaxPacketSize0    = CFG_TUD_ENDPOINT0_SIZE,
    .idVendor           = DS4_VID,
    .idProduct          = DS4_PID,
    .bcdDevice          = 0x0101,
    .iManufacturer      = 0x01,
    .iProduct           = 0x02,
    .iSerialNumber      = 0x03,
    .bNumConfigurations = 0x01
};

static tusb_desc_device_t const desc_device_xinput = {
    .bLength            = sizeof(tusb_desc_device_t),
    .bDescriptorType    = TUSB_DESC_DEVICE,
    .bcdUSB             = 0x0200,
    .bDeviceClass       = TUSB_CLASS_MISC,
    .bDeviceSubClass    = MISC_SUBCLASS_COMMON,
    .bDeviceProtocol    = MISC_PROTOCOL_IAD,
    .bMaxPacketSize0    = CFG_TUD_ENDPOINT0_SIZE,
    .idVendor           = XINPUT_VID,
    .idProduct          = XINPUT_PID,
    .bcdDevice          = 0x0117, // Mode 1 Single: always-on Vendor HID 0xFF00
    .iManufacturer      = 0x01,
    .iProduct           = 0x02,
    .iSerialNumber      = 0x03,
    .bNumConfigurations = 0x01
};

static tusb_desc_device_t const desc_device_xinput_dual = {
    .bLength            = sizeof(tusb_desc_device_t),
    .bDescriptorType    = TUSB_DESC_DEVICE,
    .bcdUSB             = 0x0200,
    .bDeviceClass       = TUSB_CLASS_MISC,
    .bDeviceSubClass    = MISC_SUBCLASS_COMMON,
    .bDeviceProtocol    = MISC_PROTOCOL_IAD,
    .bMaxPacketSize0    = CFG_TUD_ENDPOINT0_SIZE,
    .idVendor           = XINPUT_VID,
    .idProduct          = XINPUT_PID,
    .bcdDevice          = 0x0116,
    .iManufacturer      = 0x01,
    .iProduct           = 0x02,
    .iSerialNumber      = 0x03,
    .bNumConfigurations = 0x01
};

static tusb_desc_device_t const desc_device_remote = {
    .bLength            = sizeof(tusb_desc_device_t),
    .bDescriptorType    = TUSB_DESC_DEVICE,
    .bcdUSB             = 0x0200,
    .bDeviceClass       = TUSB_CLASS_MISC,
    .bDeviceSubClass    = MISC_SUBCLASS_COMMON,
    .bDeviceProtocol    = MISC_PROTOCOL_IAD,
    .bMaxPacketSize0    = CFG_TUD_ENDPOINT0_SIZE,
    .idVendor           = REMOTE_VID,
    .idProduct          = REMOTE_PID,
    .bcdDevice          = 0x0102, // Mode 1 Single: always-on Vendor HID 0xFF00
    .iManufacturer      = 0x01,
    .iProduct           = 0x08, // "StadiaWave Remote"
    .iSerialNumber      = 0x03,
    .bNumConfigurations = 0x01
};

uint8_t const *tud_descriptor_device_cb(void)
{
    if (s_gamepad_mode == USB_GAMEPAD_MODE_XINPUT) {
        return s_dual_mode ? (uint8_t const *)&desc_device_xinput_dual
                           : (uint8_t const *)&desc_device_xinput;
    }
    if (s_gamepad_mode == USB_GAMEPAD_MODE_REMOTE) {
        return (uint8_t const *)&desc_device_remote;
    }
    return s_dual_mode ? (uint8_t const *)&desc_device_ds4_dual
                       : (uint8_t const *)&desc_device_ds4;
}

//--------------------------------------------------------------------+
// DualShock 4 USB HID Report Descriptor
//--------------------------------------------------------------------+
static uint8_t const desc_hid_report[] = {
    0x05, 0x01,        // Usage Page (Generic Desktop Ctrls)
    0x09, 0x05,        // Usage (Game Pad)
    0xA1, 0x01,        // Collection (Application)
    0x85, 0x01,        //   Report ID (1)
    0x09, 0x30,        //   Usage (X)
    0x09, 0x31,        //   Usage (Y)
    0x09, 0x32,        //   Usage (Z)
    0x09, 0x35,        //   Usage (Rz)
    0x15, 0x00,        //   Logical Minimum (0)
    0x26, 0xFF, 0x00,  //   Logical Maximum (255)
    0x75, 0x08,        //   Report Size (8)
    0x95, 0x04,        //   Report Count (4)
    0x81, 0x02,        //   Input (Data,Var,Abs)
    0x09, 0x39,        //   Usage (Hat switch)
    0x15, 0x00,        //   Logical Minimum (0)
    0x25, 0x07,        //   Logical Maximum (7)
    0x35, 0x00,        //   Physical Minimum (0)
    0x46, 0x3B, 0x01,  //   Physical Maximum (315)
    0x65, 0x14,        //   Unit (System: English Rotation, Length: Centimeter)
    0x75, 0x04,        //   Report Size (4)
    0x95, 0x01,        //   Report Count (1)
    0x81, 0x42,        //   Input (Data,Var,Abs,Null)
    0x65, 0x00,        //   Unit (None)
    0x05, 0x09,        //   Usage Page (Button)
    0x19, 0x01,        //   Usage Minimum (0x01)
    0x29, 0x0E,        //   Usage Maximum (0x0E) - 14 buttons
    0x15, 0x00,        //   Logical Minimum (0)
    0x25, 0x01,        //   Logical Maximum (1)
    0x75, 0x01,        //   Report Size (1)
    0x95, 0x0E,        //   Report Count (14)
    0x81, 0x02,        //   Input (Data,Var,Abs)
    0x06, 0x00, 0xFF,  //   Usage Page (Vendor Defined 0xFF00)
    0x09, 0x20,        //   Usage (0x20)
    0x75, 0x06,        //   Report Size (6)
    0x95, 0x01,        //   Report Count (1)
    0x15, 0x00,        //   Logical Minimum (0)
    0x25, 0x3F,        //   Logical Maximum (63)
    0x81, 0x02,        //   Input (Data,Var,Abs)
    0x05, 0x01,        //   Usage Page (Generic Desktop Ctrls)
    0x09, 0x33,        //   Usage (Rx) - L2 trigger
    0x09, 0x34,        //   Usage (Ry) - R2 trigger
    0x15, 0x00,        //   Logical Minimum (0)
    0x26, 0xFF, 0x00,  //   Logical Maximum (255)
    0x75, 0x08,        //   Report Size (8)
    0x95, 0x02,        //   Report Count (2)
    0x81, 0x02,        //   Input (Data,Var,Abs)
    0x06, 0x00, 0xFF,  //   Usage Page (Vendor Defined 0xFF00)
    0x09, 0x21,        //   Usage (0x21)
    0x95, 0x36,        //   Report Count (54) - Remaining DS4 input bytes (total 64 bytes with Report ID)
    0x81, 0x02,        //   Input (Data,Var,Abs)

    // Output Report 0x05 (Rumble + Lightbar RGB)
    0x85, 0x05,        //   Report ID (5)
    0x09, 0x22,        //   Usage (0x22)
    0x95, 0x1F,        //   Report Count (31)
    0x91, 0x02,        //   Output (Data,Var,Abs)

    // Feature Report 0x02 (IMU/Stick Calibration)
    0x85, 0x02,        //   Report ID (2)
    0x09, 0x24,        //   Usage (0x24)
    0x95, 0x24,        //   Report Count (36)
    0xB1, 0x02,        //   Feature (Data,Var,Abs)

    // Feature Report 0x12 (Pairing MAC Info)
    0x85, 0x12,        //   Report ID (18)
    0x09, 0x26,        //   Usage (0x26)
    0x95, 0x0F,        //   Report Count (15)
    0xB1, 0x02,        //   Feature (Data,Var,Abs)

    // Feature Report 0xA3 (Firmware Version/Date)
    0x85, 0xA3,        //   Report ID (163)
    0x09, 0x25,        //   Usage (0x25)
    0x95, 0x30,        //   Report Count (48)
    0xB1, 0x02,        //   Feature (Data,Var,Abs)

    // Feature Report 0xF0 (StadiaWave Companion Control)
    0x85, 0xF0,        //   Report ID (0xF0)
    0x09, 0xF0,        //   Usage (0xF0)
    0x95, 0x3F,        //   Report Count (63)
    0xB1, 0x02,        //   Feature (Data,Var,Abs)
    0xC0               // End Collection
};

//--------------------------------------------------------------------+
// StadiaWave Remote Vendor HID Report Descriptor (Usage Page 0xFF00)
//--------------------------------------------------------------------+
static uint8_t const desc_hid_report_remote[] = {
    0x06, 0x00, 0xFF,  // Usage Page (Vendor Defined 0xFF00)
    0x09, 0x01,        // Usage (0x01)
    0xA1, 0x01,        // Collection (Application)
    0x15, 0x00,        //   Logical Minimum (0)
    0x26, 0xFF, 0x00,  //   Logical Maximum (255)
    0x75, 0x08,        //   Report Size (8)

    // Input Report 0x10 (63B payload -> 64B total: 17 buttons, sticks, triggers, telemetry)
    0x85, 0x10,        //   Report ID (0x10)
    0x09, 0x10,        //   Usage (0x10)
    0x95, 0x3F,        //   Report Count (63)
    0x81, 0x02,        //   Input (Data,Var,Abs)

    // Output Report 0x20 (63B payload -> 64B total: rumble, mic, mode switch, BLE prov)
    0x85, 0x20,        //   Report ID (0x20)
    0x09, 0x20,        //   Usage (0x20)
    0x95, 0x3F,        //   Report Count (63)
    0x91, 0x02,        //   Output (Data,Var,Abs)

    // Feature Report 0xF0 (63B payload -> 64B total: control commands)
    0x85, 0xF0,        //   Report ID (0xF0)
    0x09, 0xF0,        //   Usage (0xF0)
    0x95, 0x3F,        //   Report Count (63)
    0xB1, 0x02,        //   Feature (Data,Var,Abs)
    0xC0               // End Collection
};

static uint8_t const desc_hid_report_remote_kbm[] = {
    TUD_HID_REPORT_DESC_KEYBOARD(HID_REPORT_ID(0x02)),
    TUD_HID_REPORT_DESC_MOUSE(HID_REPORT_ID(0x03))
};

uint8_t const *tud_hid_descriptor_report_cb(uint8_t instance)
{
    if (s_gamepad_mode == USB_GAMEPAD_MODE_REMOTE) {
        return (instance == 1) ? desc_hid_report_remote_kbm : desc_hid_report_remote;
    }
    if (s_gamepad_mode == USB_GAMEPAD_MODE_XINPUT) {
        // Mode 1 Single XInput exposes one HID interface (Interface 6, instance 0): Vendor 0xFF00
        return desc_hid_report_remote;
    }
    // DS4 mode: instance 0 is P1 DS4; instance 1 is Vendor 0xFF00 (single) or P2 DS4 (dual)
    if (!s_dual_mode && instance == 1) {
        return desc_hid_report_remote;
    }
    return desc_hid_report;
}

//--------------------------------------------------------------------+
// Configuration Descriptors (Single & Dual Gamepad + 1x UAC 2.0 P1 Audio)
//--------------------------------------------------------------------+
// Endpoint Budget on ESP32-S3 (Limit: EP0 + 6 EPs, max 5 IN EPs):
//   EP0:  Control (1 IN, 1 OUT)
//   0x01: P1 Gamepad OUT (Rumble / LED)
//   0x81: P1 Gamepad IN  (Buttons / Sticks)
//   0x02: UAC Speaker OUT (P1)
//   0x82: UAC Microphone IN (P1)
//   0x83: UAC Speaker Feedback IN (P1)
//   0x04: Mode 1 Single Vendor HID 0xFF00 OUT / Dual P2 Gamepad OUT
//   0x84: Mode 1 Single Vendor HID 0xFF00 IN  / Dual P2 Gamepad IN / Remote KBM IN
// Total active IN = 5 (<= 5 exact fit!), Total active OUT = 4.
#define EPNUM_HID_OUT         0x01
#define EPNUM_HID_IN          0x81
#define EPNUM_AUDIO_OUT       0x02
#define EPNUM_AUDIO_IN        0x82
#define EPNUM_AUDIO_FB        0x83
#define EPNUM_HID2_OUT        0x04
#define EPNUM_HID2_IN         0x84
#define EPNUM_REMOTE_KBM_IN   0x84

#define TUD_AUDIO_SPK_FUNC_DESCRIPTOR(_itfnum, _stridx, _epout, _epfb) \
    TUD_AUDIO_DESC_IAD(_itfnum, 2, _stridx), \
    TUD_AUDIO_DESC_STD_AC(_itfnum, 0x00, _stridx), \
    TUD_AUDIO_DESC_CS_AC(0x0200, AUDIO_FUNC_HEADSET, TUD_AUDIO_SPK_DESC_CS_AC_TOTAL_LEN, AUDIO_CS_AS_INTERFACE_CTRL_LATENCY_POS), \
    TUD_AUDIO_DESC_CLK_SRC(UAC2_ENTITY_CLOCK, 3, 7, 0x00, 0x00), \
    TUD_AUDIO_DESC_INPUT_TERM(UAC2_ENTITY_SPK_INPUT_TERMINAL, AUDIO_TERM_TYPE_USB_STREAMING, 0x00, UAC2_ENTITY_CLOCK, SPEAK_CHANNEL_NUM, AUDIO_CHANNEL_CONFIG_NON_PREDEFINED, 0x00, (AUDIO_CTRL_R << AUDIO_IN_TERM_CTRL_CONNECTOR_POS), 0x00), \
    TUD_AUDIO_DESC_FEATURE_UNIT_N_CHANNEL(TUD_AUDIO_DESC_SPK_FEATURE_UNIT_N_CHANNEL_LEN, UAC2_ENTITY_SPK_FEATURE_UNIT, UAC2_ENTITY_SPK_INPUT_TERMINAL, 0x00, INPUT_CTRL), \
    TUD_AUDIO_DESC_OUTPUT_TERM(UAC2_ENTITY_SPK_OUTPUT_TERMINAL, AUDIO_TERM_TYPE_OUT_HEADPHONES, 0x00, UAC2_ENTITY_SPK_FEATURE_UNIT, UAC2_ENTITY_CLOCK, 0x0000, 0x00), \
    TUD_AUDIO_DESC_STD_AS_INT(_itfnum + 1, 0x00, 0x00, _stridx), \
    TUD_AUDIO_DESC_STD_AS_INT(_itfnum + 1, 0x01, 0x02, _stridx), \
    TUD_AUDIO_DESC_CS_AS_INT(UAC2_ENTITY_SPK_INPUT_TERMINAL, AUDIO_CTRL_NONE, AUDIO_FORMAT_TYPE_I, AUDIO_DATA_FORMAT_TYPE_I_PCM, SPEAK_CHANNEL_NUM, AUDIO_CHANNEL_CONFIG_NON_PREDEFINED, 0x00), \
    TUD_AUDIO_DESC_TYPE_I_FORMAT(CFG_TUD_AUDIO_FUNC_1_FORMAT_1_N_BYTES_PER_SAMPLE_RX, CFG_TUD_AUDIO_FUNC_1_FORMAT_1_RESOLUTION_RX), \
    TUD_AUDIO_DESC_STD_AS_ISO_EP(_epout, (TUSB_XFER_ISOCHRONOUS | TUSB_ISO_EP_ATT_ASYNCHRONOUS | TUSB_ISO_EP_ATT_DATA), CFG_TUD_AUDIO_FUNC_1_FORMAT_1_EP_SZ_OUT, 1), \
    TUD_AUDIO_DESC_CS_AS_ISO_EP(AUDIO_CS_AS_ISO_DATA_EP_ATT_NON_MAX_PACKETS_OK, AUDIO_CTRL_NONE, AUDIO_CS_AS_ISO_DATA_EP_LOCK_DELAY_UNIT_MILLISEC, 0x0001), \
    TUD_AUDIO_DESC_STD_AS_ISO_FB_EP(_epfb, 4, 1)

#define TUD_AUDIO_MIC_FUNC_DESCRIPTOR(_itfnum, _stridx, _epin) \
    TUD_AUDIO_DESC_IAD(_itfnum, 2, _stridx), \
    TUD_AUDIO_DESC_STD_AC(_itfnum, 0x00, _stridx), \
    TUD_AUDIO_DESC_CS_AC(0x0200, AUDIO_FUNC_MICROPHONE, TUD_AUDIO_MIC_DESC_CS_AC_TOTAL_LEN, AUDIO_CS_AS_INTERFACE_CTRL_LATENCY_POS), \
    TUD_AUDIO_DESC_CLK_SRC(UAC2_ENTITY_CLOCK, 1, 1, UAC2_ENTITY_MIC_INPUT_TERMINAL, 0x00), \
    TUD_AUDIO_DESC_INPUT_TERM(UAC2_ENTITY_MIC_INPUT_TERMINAL, AUDIO_TERM_TYPE_IN_GENERIC_MIC, UAC2_ENTITY_MIC_OUTPUT_TERMINAL, UAC2_ENTITY_CLOCK, MIC_CHANNEL_NUM, AUDIO_CHANNEL_CONFIG_FRONT_CENTER, 0x00, (AUDIO_CTRL_R << AUDIO_IN_TERM_CTRL_CONNECTOR_POS), 0x00), \
    TUD_AUDIO_DESC_OUTPUT_TERM(UAC2_ENTITY_MIC_OUTPUT_TERMINAL, AUDIO_TERM_TYPE_USB_STREAMING, UAC2_ENTITY_MIC_INPUT_TERMINAL, UAC2_ENTITY_MIC_FEATURE_TERMINAL, UAC2_ENTITY_CLOCK, 0x0000, 0x00), \
    TUD_AUDIO_DESC_FEATURE_UNIT_N_CHANNEL(TUD_AUDIO_DESC_MIC_FEATURE_UNIT_N_CHANNEL_LEN, UAC2_ENTITY_MIC_FEATURE_TERMINAL, UAC2_ENTITY_MIC_INPUT_TERMINAL, 0x00, MIC_CTRL), \
    TUD_AUDIO_DESC_STD_AS_INT(_itfnum + 1, 0x00, 0x00, _stridx), \
    TUD_AUDIO_DESC_STD_AS_INT(_itfnum + 1, 0x01, 0x01, _stridx), \
    TUD_AUDIO_DESC_CS_AS_INT(UAC2_ENTITY_MIC_OUTPUT_TERMINAL, AUDIO_CTRL_NONE, AUDIO_FORMAT_TYPE_I, AUDIO_DATA_FORMAT_TYPE_I_PCM, MIC_CHANNEL_NUM, AUDIO_CHANNEL_CONFIG_FRONT_CENTER, 0x00), \
    TUD_AUDIO_DESC_TYPE_I_FORMAT(CFG_TUD_AUDIO_FUNC_2_FORMAT_1_N_BYTES_PER_SAMPLE_TX, CFG_TUD_AUDIO_FUNC_2_FORMAT_1_RESOLUTION_TX), \
    TUD_AUDIO_DESC_STD_AS_ISO_EP(_epin, (TUSB_XFER_ISOCHRONOUS | TUSB_ISO_EP_ATT_ASYNCHRONOUS | TUSB_ISO_EP_ATT_DATA), CFG_TUD_AUDIO_FUNC_2_FORMAT_1_EP_SZ_IN, 1), \
    TUD_AUDIO_DESC_CS_AS_ISO_EP(AUDIO_CS_AS_ISO_DATA_EP_ATT_NON_MAX_PACKETS_OK, AUDIO_CTRL_NONE, AUDIO_CS_AS_ISO_DATA_EP_LOCK_DELAY_UNIT_UNDEFINED, 0x0000)

// Xbox 360 XInput Interface Descriptor (9B Interface + 17B XInput Class + 7B EP IN + 7B EP OUT = 40B)
#define TUD_XINPUT_DESC_LEN (9 + 17 + 7 + 7)
#define TUD_XINPUT_DESCRIPTOR(_itfnum, _stridx, _epin, _epout) \
    9, TUSB_DESC_INTERFACE, _itfnum, 0x00, 0x02, 0xFF, 0x5D, 0x01, _stridx, \
    0x11, 0x21, 0x00, 0x01, 0x01, 0x25, _epin, 0x14, 0x00, 0x00, 0x00, 0x00, 0x13, _epout, 0x08, 0x00, 0x00, \
    7, TUSB_DESC_ENDPOINT, _epin, TUSB_XFER_INTERRUPT, U16_TO_U8S_LE(32), 4, \
    7, TUSB_DESC_ENDPOINT, _epout, TUSB_XFER_INTERRUPT, U16_TO_U8S_LE(32), 8

// 0-Endpoint WinUSB Control Interface for Windows XInput -> Remote wake (0 EPs, 0 FIFO)
#define TUD_WINUSB_CTRL_DESC_LEN 9
#define TUD_WINUSB_CTRL_DESCRIPTOR(_itfnum, _stridx) \
    9, TUSB_DESC_INTERFACE, _itfnum, 0x00, 0x00, 0xFF, 0x57, 0x01, _stridx

#define CONFIG_TOTAL_LEN_DS4_BASE     (TUD_CONFIG_DESC_LEN + TUD_HID_INOUT_DESC_LEN + TUD_AUDIO_SPK_FUNC_DESC_LEN + TUD_AUDIO_MIC_FUNC_DESC_LEN)
#define CONFIG_TOTAL_LEN_DS4          (CONFIG_TOTAL_LEN_DS4_BASE + TUD_HID_INOUT_DESC_LEN)
#define CONFIG_TOTAL_LEN_DS4_DUAL     (CONFIG_TOTAL_LEN_DS4_BASE + TUD_HID_INOUT_DESC_LEN)
#define CONFIG_TOTAL_LEN_XINPUT_BASE  (TUD_CONFIG_DESC_LEN + TUD_XINPUT_DESC_LEN + TUD_AUDIO_SPK_FUNC_DESC_LEN + TUD_AUDIO_MIC_FUNC_DESC_LEN + TUD_WINUSB_CTRL_DESC_LEN)
#define CONFIG_TOTAL_LEN_XINPUT       (CONFIG_TOTAL_LEN_XINPUT_BASE + TUD_HID_INOUT_DESC_LEN)
#define CONFIG_TOTAL_LEN_XINPUT_DUAL  (CONFIG_TOTAL_LEN_XINPUT_BASE + TUD_XINPUT_DESC_LEN)
#define CONFIG_TOTAL_LEN_REMOTE       (TUD_CONFIG_DESC_LEN + TUD_HID_INOUT_DESC_LEN + TUD_AUDIO_SPK_FUNC_DESC_LEN + TUD_AUDIO_MIC_FUNC_DESC_LEN + TUD_HID_DESC_LEN)

static uint8_t const desc_configuration_ds4[] = {
    TUD_CONFIG_DESCRIPTOR(1, ITF_NUM_TOTAL_DS4_SINGLE, 0, CONFIG_TOTAL_LEN_DS4, TUSB_DESC_CONFIG_ATT_REMOTE_WAKEUP, 250),

    // DS4 HID Interface (0) - P1 (instance 0)
    TUD_HID_INOUT_DESCRIPTOR(ITF_NUM_HID, 7, HID_ITF_PROTOCOL_NONE, sizeof(desc_hid_report),
                             EPNUM_HID_OUT, EPNUM_HID_IN, CFG_TUD_HID_EP_BUFSIZE, 5),

    // UAC 2.0 Function 1: StadiaWave Headphone (Interfaces 1, 2)
    TUD_AUDIO_SPK_FUNC_DESCRIPTOR(ITF_NUM_AUDIO_SPK_CONTROL, 5, EPNUM_AUDIO_OUT, EPNUM_AUDIO_FB),

    // UAC 2.0 Function 2: StadiaWave Mic (Interfaces 3, 4)
    TUD_AUDIO_MIC_FUNC_DESCRIPTOR(ITF_NUM_AUDIO_MIC_CONTROL, 6, EPNUM_AUDIO_IN),

    // Mode 1 Single: Always-on Vendor HID 0xFF00 Interface (5, instance 1, EP 0x04 OUT / 0x84 IN)
    TUD_HID_INOUT_DESCRIPTOR(ITF_NUM_DS4_VENDOR_HID, 8, HID_ITF_PROTOCOL_NONE, sizeof(desc_hid_report_remote),
                             EPNUM_HID2_OUT, EPNUM_HID2_IN, CFG_TUD_HID_EP_BUFSIZE, 5),
};
_Static_assert(sizeof(desc_configuration_ds4) == CONFIG_TOTAL_LEN_DS4, "DS4 config desc length mismatch");

static uint8_t const desc_configuration_ds4_dual[] = {
    TUD_CONFIG_DESCRIPTOR(1, ITF_NUM_TOTAL_DS4_DUAL, 0, CONFIG_TOTAL_LEN_DS4_DUAL, TUSB_DESC_CONFIG_ATT_REMOTE_WAKEUP, 250),

    // DS4 HID Interface (0) - P1
    TUD_HID_INOUT_DESCRIPTOR(ITF_NUM_HID, 7, HID_ITF_PROTOCOL_NONE, sizeof(desc_hid_report),
                             EPNUM_HID_OUT, EPNUM_HID_IN, CFG_TUD_HID_EP_BUFSIZE, 5),

    // UAC 2.0 Function 1: StadiaWave Headphone (Interfaces 1, 2)
    TUD_AUDIO_SPK_FUNC_DESCRIPTOR(ITF_NUM_AUDIO_SPK_CONTROL, 5, EPNUM_AUDIO_OUT, EPNUM_AUDIO_FB),

    // UAC 2.0 Function 2: StadiaWave Mic (Interfaces 3, 4)
    TUD_AUDIO_MIC_FUNC_DESCRIPTOR(ITF_NUM_AUDIO_MIC_CONTROL, 6, EPNUM_AUDIO_IN),

    // DS4 HID Interface (5) - P2
    TUD_HID_INOUT_DESCRIPTOR(ITF_NUM_HID_P2, 11, HID_ITF_PROTOCOL_NONE, sizeof(desc_hid_report),
                             EPNUM_HID2_OUT, EPNUM_HID2_IN, CFG_TUD_HID_EP_BUFSIZE, 5),
};
_Static_assert(sizeof(desc_configuration_ds4_dual) == CONFIG_TOTAL_LEN_DS4_DUAL, "Dual DS4 config desc length mismatch");

static uint8_t const desc_configuration_xinput[] = {
    TUD_CONFIG_DESCRIPTOR(1, ITF_NUM_TOTAL_XINPUT_SINGLE, 0, CONFIG_TOTAL_LEN_XINPUT, TUSB_DESC_CONFIG_ATT_REMOTE_WAKEUP, 250),

    // Xbox 360 XInput Interface (0) - P1
    TUD_XINPUT_DESCRIPTOR(ITF_NUM_GAMEPAD, 7, EPNUM_HID_IN, EPNUM_HID_OUT),

    // UAC 2.0 Function 1: StadiaWave Headphone (Interfaces 1, 2)
    TUD_AUDIO_SPK_FUNC_DESCRIPTOR(ITF_NUM_AUDIO_SPK_CONTROL, 5, EPNUM_AUDIO_OUT, EPNUM_AUDIO_FB),

    // UAC 2.0 Function 2: StadiaWave Mic (Interfaces 3, 4)
    TUD_AUDIO_MIC_FUNC_DESCRIPTOR(ITF_NUM_AUDIO_MIC_CONTROL, 6, EPNUM_AUDIO_IN),

    // WinUSB 0-EP Control Interface (5)
    TUD_WINUSB_CTRL_DESCRIPTOR(ITF_NUM_XINPUT_WINUSB, 10),

    // Mode 1 Single: Always-on Vendor HID 0xFF00 Interface (6, instance 0, EP 0x04 OUT / 0x84 IN)
    TUD_HID_INOUT_DESCRIPTOR(ITF_NUM_XINPUT_VENDOR_HID, 8, HID_ITF_PROTOCOL_NONE, sizeof(desc_hid_report_remote),
                             EPNUM_HID2_OUT, EPNUM_HID2_IN, CFG_TUD_HID_EP_BUFSIZE, 5),
};
_Static_assert(sizeof(desc_configuration_xinput) == CONFIG_TOTAL_LEN_XINPUT, "XInput config desc length mismatch");

static uint8_t const desc_configuration_xinput_dual[] = {
    TUD_CONFIG_DESCRIPTOR(1, ITF_NUM_TOTAL_XINPUT_DUAL, 0, CONFIG_TOTAL_LEN_XINPUT_DUAL, TUSB_DESC_CONFIG_ATT_REMOTE_WAKEUP, 250),

    // Xbox 360 XInput Interface (0) - P1
    TUD_XINPUT_DESCRIPTOR(ITF_NUM_GAMEPAD, 7, EPNUM_HID_IN, EPNUM_HID_OUT),

    // UAC 2.0 Function 1: StadiaWave Headphone (Interfaces 1, 2)
    TUD_AUDIO_SPK_FUNC_DESCRIPTOR(ITF_NUM_AUDIO_SPK_CONTROL, 5, EPNUM_AUDIO_OUT, EPNUM_AUDIO_FB),

    // UAC 2.0 Function 2: StadiaWave Mic (Interfaces 3, 4)
    TUD_AUDIO_MIC_FUNC_DESCRIPTOR(ITF_NUM_AUDIO_MIC_CONTROL, 6, EPNUM_AUDIO_IN),

    // Xbox 360 XInput Interface (5) - P2
    TUD_XINPUT_DESCRIPTOR(ITF_NUM_XINPUT_P2, 11, EPNUM_HID2_IN, EPNUM_HID2_OUT),

    // WinUSB 0-EP Control Interface (6)
    TUD_WINUSB_CTRL_DESCRIPTOR(ITF_NUM_XINPUT_DUAL_WINUSB, 10),
};
_Static_assert(sizeof(desc_configuration_xinput_dual) == CONFIG_TOTAL_LEN_XINPUT_DUAL, "Dual XInput config desc length mismatch");

static uint8_t const desc_configuration_remote[] = {
    TUD_CONFIG_DESCRIPTOR(1, ITF_NUM_TOTAL_REMOTE, 0, CONFIG_TOTAL_LEN_REMOTE, TUSB_DESC_CONFIG_ATT_REMOTE_WAKEUP, 250),

    // StadiaWave Remote Vendor HID Interface (0)
    TUD_HID_INOUT_DESCRIPTOR(ITF_NUM_HID, 8, HID_ITF_PROTOCOL_NONE, sizeof(desc_hid_report_remote),
                             EPNUM_HID_OUT, EPNUM_HID_IN, CFG_TUD_HID_EP_BUFSIZE, 5),

    // UAC 2.0 Function 1: StadiaWave Headphone (Interfaces 1, 2)
    TUD_AUDIO_SPK_FUNC_DESCRIPTOR(ITF_NUM_AUDIO_SPK_CONTROL, 5, EPNUM_AUDIO_OUT, EPNUM_AUDIO_FB),

    // UAC 2.0 Function 2: StadiaWave Mic (Interfaces 3, 4)
    TUD_AUDIO_MIC_FUNC_DESCRIPTOR(ITF_NUM_AUDIO_MIC_CONTROL, 6, EPNUM_AUDIO_IN),

    // Standard HID Keyboard + Mouse Interface (5, EP 0x84 IN-only)
    TUD_HID_DESCRIPTOR(ITF_NUM_REMOTE_KBM, 9, HID_ITF_PROTOCOL_NONE, sizeof(desc_hid_report_remote_kbm),
                       EPNUM_REMOTE_KBM_IN, 16, 5),
};
_Static_assert(sizeof(desc_configuration_remote) == CONFIG_TOTAL_LEN_REMOTE, "Remote config desc length mismatch");

uint8_t const *tud_descriptor_configuration_cb(uint8_t index)
{
    (void)index;
    if (s_gamepad_mode == USB_GAMEPAD_MODE_XINPUT) {
        return s_dual_mode ? desc_configuration_xinput_dual : desc_configuration_xinput;
    }
    if (s_gamepad_mode == USB_GAMEPAD_MODE_REMOTE) {
        return desc_configuration_remote;
    }
    return s_dual_mode ? desc_configuration_ds4_dual : desc_configuration_ds4;
}

//--------------------------------------------------------------------+
// String Descriptors
//--------------------------------------------------------------------+
static char const *string_desc_arr[] = {
    (const char[]){0x09, 0x04},       // 0: English (0x0409)
    "StadiaWave",                     // 1: Manufacturer
    "StadiaWave Adapter",             // 2: Product
    "SW-0001",                        // 3: Serial
    "StadiaWave Audio",               // 4: UAC Control
    "StadiaWave Headphone",           // 5: UAC Speaker
    "StadiaWave Mic",                 // 6: UAC Mic
    "StadiaWave Gamepad",             // 7: P1 DS4 / XInput
    "StadiaWave Remote",              // 8: Companion Remote HID
    "StadiaWave Input",               // 9: Hardware Keyboard + Mouse HID
    "StadiaWave Control",             // 10: XInput WinUSB Control Interface
    "StadiaWave Gamepad P2",          // 11: P2 DS4 / XInput
};

static uint16_t _desc_str[32];

uint16_t const *tud_descriptor_string_cb(uint8_t index, uint16_t langid)
{
    (void)langid;
    uint8_t chr_count;

    if (index == 0xEE) {
        if (s_gamepad_mode == USB_GAMEPAD_MODE_XINPUT) {
            static uint16_t const ms_os_str_desc[] = {
                (uint16_t)((TUSB_DESC_STRING << 8) | 18),
                'M', 'S', 'F', 'T', '1', '0', '0',
                0x0001 // bMS_VendorCode = 0x01, bPad = 0x00
            };
            return ms_os_str_desc;
        }
        usb_bridge_notify_windows_host();
        return NULL;
    }

    if (index == 0) {
        memcpy(&_desc_str[1], string_desc_arr[0], 2);
        chr_count = 1;
    } else {
        if (index >= sizeof(string_desc_arr) / sizeof(string_desc_arr[0])) {
            return NULL;
        }
        const char *str = string_desc_arr[index];
        chr_count = (uint8_t)strlen(str);
        if (chr_count > 31) {
            chr_count = 31;
        }
        for (uint8_t i = 0; i < chr_count; i++) {
            _desc_str[1 + i] = str[i];
        }
    }

    _desc_str[0] = (uint16_t)((TUSB_DESC_STRING << 8) | (2 * chr_count + 2));
    return _desc_str;
}

#include "wifi_ap.h"
#include "display_rpc.h"
#include "game_session.h"
#include "rtc_endpoint.h"
#include "session_signaling.h"
#include "usb_bridge.h"

#include <stdio.h>
#include <string.h>
#include "esp_event.h"
#include "esp_log.h"
#include "esp_mac.h"
#include "esp_netif.h"
#include "esp_random.h"
#include "esp_wifi.h"
#include "nvs.h"

static const char *TAG = "wifi_ap";
static char s_softap_ssid[33] = "StadiaWave-0000";
static char s_softap_pass[16] = {0};

const char *wifi_ap_get_ssid(void)
{
    return s_softap_ssid;
}

const char *wifi_ap_get_pass(void)
{
    return s_softap_pass;
}

static void load_or_generate_ap_password(void)
{
    // Unambiguous lowercase alphanumeric charset (excludes 0, o, 1, l, i)
    static const char charset[] = "abcdefghjkmnpqrstuvwxyz23456789";
    const size_t charset_len = sizeof(charset) - 1;

    nvs_handle_t nvs = 0;
    if (nvs_open("stadia_wifi", NVS_READWRITE, &nvs) == ESP_OK) {
        size_t len = sizeof(s_softap_pass);
        if (nvs_get_str(nvs, "ap_pass", s_softap_pass, &len) == ESP_OK && strlen(s_softap_pass) == 8) {
            nvs_close(nvs);
            return;
        }
        uint8_t rnd[8];
        esp_fill_random(rnd, sizeof(rnd));
        for (int i = 0; i < 8; i++) {
            s_softap_pass[i] = charset[rnd[i] % charset_len];
        }
        s_softap_pass[8] = '\0';
        nvs_set_str(nvs, "ap_pass", s_softap_pass);
        nvs_commit(nvs);
        nvs_close(nvs);
    } else {
        uint8_t rnd[8];
        esp_fill_random(rnd, sizeof(rnd));
        for (int i = 0; i < 8; i++) {
            s_softap_pass[i] = charset[rnd[i] % charset_len];
        }
        s_softap_pass[8] = '\0';
    }
}

typedef struct {
    bool valid;
    uint8_t mac[6];
    uint32_t ip;
} sta_lease_t;

static sta_lease_t s_sta_leases[4];

static void wifi_event_handler(void *arg, esp_event_base_t event_base,
                               int32_t event_id, void *event_data)
{
    (void)arg;
    if (event_base == WIFI_EVENT && event_id == WIFI_EVENT_AP_STACONNECTED) {
        wifi_event_ap_staconnected_t *ev = (wifi_event_ap_staconnected_t *)event_data;
        ESP_LOGI(TAG, "Station connected: " MACSTR ", AID=%d", MAC2STR(ev->mac), ev->aid);
    } else if (event_base == WIFI_EVENT && event_id == WIFI_EVENT_AP_STADISCONNECTED) {
        wifi_event_ap_stadisconnected_t *ev = (wifi_event_ap_stadisconnected_t *)event_data;
        ESP_LOGI(TAG, "Station disconnected: " MACSTR ", AID=%d, reason=%d",
                 MAC2STR(ev->mac), ev->aid, ev->reason);
        for (int i = 0; i < 4; i++) {
            if (s_sta_leases[i].valid && memcmp(s_sta_leases[i].mac, ev->mac, 6) == 0) {
                uint32_t ip = s_sta_leases[i].ip;
                s_sta_leases[i].valid = false;
                s_sta_leases[i].ip = 0;
                int released = session_signaling_release_ip(ip);
                if (released >= 0) {
                    rtc_endpoint_reset_slot((uint8_t)released);
                    display_rpc_reset_slot((uint8_t)released);
                    game_session_reset_slot((uint8_t)released);
                    usb_bridge_reset_slot((uint8_t)released);
                }
                break;
            }
        }
    } else if (event_base == IP_EVENT && event_id == IP_EVENT_AP_STAIPASSIGNED) {
        ip_event_ap_staipassigned_t *ev = (ip_event_ap_staipassigned_t *)event_data;
        ESP_LOGI(TAG, "Controller IP assigned: " IPSTR " (" MACSTR ")",
                 IP2STR(&ev->ip), MAC2STR(ev->mac));
        int free_idx = -1;
        for (int i = 0; i < 4; i++) {
            if (s_sta_leases[i].valid && memcmp(s_sta_leases[i].mac, ev->mac, 6) == 0) {
                s_sta_leases[i].ip = ev->ip.addr;
                free_idx = i;
                break;
            }
            if (!s_sta_leases[i].valid && free_idx < 0) {
                free_idx = i;
            }
        }
        if (free_idx >= 0) {
            s_sta_leases[free_idx].valid = true;
            memcpy(s_sta_leases[free_idx].mac, ev->mac, 6);
            s_sta_leases[free_idx].ip = ev->ip.addr;
        }
    }
}

esp_err_t wifi_ap_init(void)
{
    ESP_ERROR_CHECK(esp_netif_init());
    ESP_ERROR_CHECK(esp_event_loop_create_default());
    esp_netif_create_default_wifi_ap();

    wifi_init_config_t cfg = WIFI_INIT_CONFIG_DEFAULT();
    ESP_ERROR_CHECK(esp_wifi_init(&cfg));

    ESP_ERROR_CHECK(esp_event_handler_instance_register(
        WIFI_EVENT, ESP_EVENT_ANY_ID, &wifi_event_handler, NULL, NULL));
    ESP_ERROR_CHECK(esp_event_handler_instance_register(
        IP_EVENT, IP_EVENT_AP_STAIPASSIGNED, &wifi_event_handler, NULL, NULL));

    uint8_t mac[6] = {0};
    ESP_ERROR_CHECK(esp_read_mac(mac, ESP_MAC_WIFI_SOFTAP));
    snprintf(s_softap_ssid, sizeof(s_softap_ssid), "%s%02X%02X",
             STADIA_SOFTAP_SSID_PREFIX, mac[4], mac[5]);
    load_or_generate_ap_password();

    wifi_config_t wifi_config = {
        .ap = {
            .channel = STADIA_SOFTAP_CHANNEL,
            .max_connection = 4,
            .authmode = WIFI_AUTH_WPA2_PSK,
            .pairwise_cipher = WIFI_CIPHER_TYPE_CCMP,
            .pmf_cfg = {
                .capable = false,
                .required = false,
            },
        },
    };
    size_t ssid_len = strlen(s_softap_ssid);
    memcpy(wifi_config.ap.ssid, s_softap_ssid, ssid_len);
    wifi_config.ap.ssid_len = (uint8_t)ssid_len;
    memcpy(wifi_config.ap.password, s_softap_pass, strlen(s_softap_pass));

    ESP_ERROR_CHECK(esp_wifi_set_mode(WIFI_MODE_AP));
    ESP_ERROR_CHECK(esp_wifi_set_config(WIFI_IF_AP, &wifi_config));
    ESP_ERROR_CHECK(esp_wifi_start());
    esp_wifi_set_ps(WIFI_PS_NONE);

    ESP_LOGI(TAG, "SoftAP started: SSID='%s', PASS='%s', CH=%d",
             s_softap_ssid, s_softap_pass, STADIA_SOFTAP_CHANNEL);
    return ESP_OK;
}

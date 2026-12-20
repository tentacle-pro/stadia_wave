#include "hw_attest.h"

#include <string.h>
#include "esp_efuse.h"
#include "esp_efuse_table.h"
#include "esp_hmac.h"
#include "esp_log.h"
#include "esp_mac.h"

static const char *TAG = "hw_attest";

void hw_attest_compute(uint8_t key_slot, const uint8_t nonce[32], hw_attest_resp_t *out)
{
    if (!out) return;
    memset(out, 0, sizeof(*out));
    memcpy(out->magic, "SWAV", 4);
    out->cmd = 0x0D;
    out->key_slot = key_slot;

    if (esp_efuse_mac_get_default(out->chip_mac) != ESP_OK) {
        memset(out->chip_mac, 0, sizeof(out->chip_mac));
    }

    if (esp_efuse_read_block(EFUSE_BLK_USER_DATA, out->batch_id, 0, HW_ATTEST_BATCH_ID_LEN * 8) != ESP_OK) {
        memset(out->batch_id, 0, sizeof(out->batch_id));
    }

    if (key_slot > 5 || !nonce) {
        out->status = HW_ATTEST_STATUS_NOT_PROVISIONED;
        out->mode = HW_ATTEST_MODE_NONE;
        ESP_LOGW(TAG, "Invalid attestation request (slot=%u, nonce=%p)", key_slot, (const void *)nonce);
        return;
    }

    esp_efuse_block_t blk = (esp_efuse_block_t)(EFUSE_BLK_KEY0 + key_slot);
    esp_efuse_purpose_t purpose = esp_efuse_get_key_purpose(blk);

    if (purpose != ESP_EFUSE_KEY_PURPOSE_HMAC_UP) {
        out->status = HW_ATTEST_STATUS_NOT_PROVISIONED;
        out->mode = HW_ATTEST_MODE_NONE;
        ESP_LOGI(TAG, "Attestation slot=%u not provisioned (purpose=%d, mac=%02X:%02X:%02X:%02X:%02X:%02X)",
                 out->key_slot, (int)purpose,
                 out->chip_mac[0], out->chip_mac[1], out->chip_mac[2],
                 out->chip_mac[3], out->chip_mac[4], out->chip_mac[5]);
        return;
    }

    hmac_key_id_t hid = (hmac_key_id_t)(HMAC_KEY0 + key_slot);
    esp_err_t err = esp_hmac_calculate(hid, nonce, 32, out->hmac);
    out->mode = HW_ATTEST_MODE_EFUSE_HW;
    if (err == ESP_OK) {
        out->status = HW_ATTEST_STATUS_OK;
        ESP_LOGI(TAG, "HW eFuse HMAC_UP attestation OK (slot=%u, mac=%02X:%02X:%02X:%02X:%02X:%02X)",
                 out->key_slot,
                 out->chip_mac[0], out->chip_mac[1], out->chip_mac[2],
                 out->chip_mac[3], out->chip_mac[4], out->chip_mac[5]);
    } else {
        out->status = HW_ATTEST_STATUS_ERR_HMAC;
        ESP_LOGE(TAG, "esp_hmac_calculate failed: %s", esp_err_to_name(err));
    }
}

#import <Foundation/Foundation.h>
#import <xpc/xpc.h>

static xpc_object_t exchange(const char *service, const char *requirement, xpc_object_t request) {
    if (@available(macOS 12, *)) {
        xpc_connection_t connection = xpc_connection_create(service, NULL);
        xpc_connection_set_event_handler(connection, ^(xpc_object_t event) { (void)event; });
        int status = xpc_connection_set_peer_code_signing_requirement(connection, requirement);
        xpc_connection_activate(connection);
        if (status != 0) {
            xpc_connection_cancel(connection);
            return nil;
        }
        // 키체인 승인 대기가 끝나도 지연된 응답이 Rust 버퍼에 접근해서는 안 된다.
        dispatch_semaphore_t ready = dispatch_semaphore_create(0);
        __block xpc_object_t response = nil;
        xpc_connection_send_message_with_reply(connection, request, NULL, ^(xpc_object_t reply) {
            response = reply;
            dispatch_semaphore_signal(ready);
        });
        long timeout = dispatch_semaphore_wait(ready,
            dispatch_time(DISPATCH_TIME_NOW, 120 * NSEC_PER_SEC));
        xpc_connection_cancel(connection);
        if (timeout || !response || xpc_get_type(response) != XPC_TYPE_DICTIONARY) return nil;
        return response;
    }
    return nil;
}

size_t hsm_read_g10(const char *requirement, const char *account, const char *origin,
                    uint8_t *output, size_t capacity) {
    @autoreleasepool {
        xpc_object_t request = xpc_dictionary_create_empty();
        xpc_dictionary_set_string(request, "account", account);
        xpc_dictionary_set_string(request, "origin", origin);

        xpc_object_t response = exchange("com.homeservermonitor.gpui-preview.keychain", requirement, request);
        if (!response) return 0;
        size_t length = 0;
        const void *data = xpc_dictionary_get_data(response, "credential", &length);
        if (!data || length > capacity) return 0;
        memcpy(output, data, length);
        return length;
    }
}

// 조회 시 0은 미등록, 음수는 접근 실패다. 저장·삭제도 명시적인 성공 응답을 요구한다.
static int credential(const char *service, const char *requirement, const char *operation, uint8_t *buffer, size_t length) {
    @autoreleasepool {
        xpc_object_t request = xpc_dictionary_create_empty();
        xpc_dictionary_set_string(request, "operation", operation);
        if (strcmp(operation, "save") == 0) {
            xpc_dictionary_set_data(request, "credential", buffer, length);
        }
        xpc_object_t response = exchange(service, requirement, request);
        if (!response || !xpc_dictionary_get_bool(response, "ok")) return -1;
        if (strcmp(operation, "load") != 0) return 0;
        size_t count = 0;
        const void *data = xpc_dictionary_get_data(response, "credential", &count);
        if (!data) return 0;
        if (count > length || count > 4096) return -1;
        memcpy(buffer, data, count);
        return (int)count;
    }
}

int hsm_cloudflare(const char *requirement, const char *operation, uint8_t *buffer, size_t length) {
    return credential("com.homeservermonitor.gpui-preview.cloudflare", requirement, operation, buffer, length);
}

int hsm_proxmox(const char *requirement, const char *operation, uint8_t *buffer, size_t length) {
    return credential("com.homeservermonitor.gpui-preview.proxmox", requirement, operation, buffer, length);
}

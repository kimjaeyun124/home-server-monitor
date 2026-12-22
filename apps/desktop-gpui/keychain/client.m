#import <Foundation/Foundation.h>
#import <xpc/xpc.h>

size_t hsm_read_g10(const char *requirement, const char *account, const char *origin,
                    uint8_t *output, size_t capacity) {
    if (@available(macOS 12, *)) {
        @autoreleasepool {
            xpc_connection_t connection = xpc_connection_create(
                "com.homeservermonitor.gpui-preview.keychain", NULL);
            xpc_connection_set_event_handler(connection, ^(xpc_object_t event) { (void)event; });
            int status = xpc_connection_set_peer_code_signing_requirement(connection, requirement);
            xpc_connection_activate(connection);
            if (status != 0) {
                xpc_connection_cancel(connection);
                return 0;
            }
            xpc_object_t request = xpc_dictionary_create_empty();
            xpc_dictionary_set_string(request, "account", account);
            xpc_dictionary_set_string(request, "origin", origin);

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
            if (timeout || !response || xpc_get_type(response) != XPC_TYPE_DICTIONARY) return 0;
            size_t length = 0;
            const void *data = xpc_dictionary_get_data(response, "credential", &length);
            if (!data || length > capacity) return 0;
            memcpy(output, data, length);
            return length;
        }
    }
    return 0;
}

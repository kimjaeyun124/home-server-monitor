#import <Foundation/Foundation.h>
#import <Security/Security.h>
#import <unistd.h>
#import <xpc/xpc.h>

// 호출자가 키체인, 서비스 또는 계정을 바꿀 수 없도록 Proxmox 기본 서버 항목 하나만 다룬다.
static bool handle(xpc_object_t request, xpc_object_t reply) {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    SecKeychainRef login = NULL;
    OSStatus status = SecKeychainCopyDomainDefault(kSecPreferencesDomainUser, &login);
#pragma clang diagnostic pop
    if (status != errSecSuccess || !login) return false;
    id keychain = CFBridgingRelease(login);
    NSMutableDictionary *query = [@{
        (__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
        (__bridge id)kSecAttrService: @"com.homeservermonitor.gpui-preview.proxmox",
        (__bridge id)kSecAttrAccount: @"default-server",
        (__bridge id)kSecMatchSearchList: @[keychain],
    } mutableCopy];
    const char *operation = xpc_dictionary_get_string(request, "operation");
    if (!operation) return false;
    if (strcmp(operation, "load") == 0) {
        query[(__bridge id)kSecReturnData] = @YES;
        query[(__bridge id)kSecMatchLimit] = (__bridge id)kSecMatchLimitOne;
        CFTypeRef value = NULL;
        status = SecItemCopyMatching((__bridge CFDictionaryRef)query, &value);
        NSData *data = CFBridgingRelease(value);
        if (status == errSecItemNotFound) return true;
        if (status != errSecSuccess || ![data isKindOfClass:[NSData class]] ||
            !data.length || data.length > 4096) return false;
        xpc_dictionary_set_data(reply, "credential", data.bytes, data.length);
        return true;
    }
    if (strcmp(operation, "forget") == 0) {
        status = SecItemDelete((__bridge CFDictionaryRef)query);
        return status == errSecSuccess || status == errSecItemNotFound;
    }
    if (strcmp(operation, "save") != 0) return false;
    size_t length = 0;
    const void *bytes = xpc_dictionary_get_data(request, "credential", &length);
    if (!bytes || !length || length > 4096) return false;
    NSData *data = [NSData dataWithBytes:bytes length:length];
    NSMutableDictionary *item = [query mutableCopy];
    [item removeObjectForKey:(__bridge id)kSecMatchSearchList];
    item[(__bridge id)kSecUseKeychain] = keychain;
    item[(__bridge id)kSecAttrLabel] = @"Home Server · Proxmox VE";
    item[(__bridge id)kSecValueData] = data;
    status = SecItemAdd((__bridge CFDictionaryRef)item, NULL);
    if (status == errSecDuplicateItem) {
        // 교체에 실패해도 기존 연결을 잃지 않도록 같은 항목을 갱신한다.
        NSDictionary *update = @{(__bridge id)kSecValueData: data};
        status = SecItemUpdate((__bridge CFDictionaryRef)query, (__bridge CFDictionaryRef)update);
    }
    return status == errSecSuccess;
}

static void acceptConnection(xpc_connection_t peer) {
    if (xpc_connection_get_euid(peer) != geteuid() ||
        xpc_connection_set_peer_code_signing_requirement(peer, HSM_APP_REQUIREMENT) != 0) {
        xpc_connection_cancel(peer);
        return;
    }
    // 창을 닫고 다시 열어도 진행 중인 저장·해제보다 조회가 앞서지 않게 한다.
    xpc_connection_set_target_queue(peer, dispatch_get_main_queue());
    xpc_connection_set_event_handler(peer, ^(xpc_object_t request) {
        @autoreleasepool {
            if (xpc_get_type(request) != XPC_TYPE_DICTIONARY) return;
            xpc_object_t reply = xpc_dictionary_create_reply(request);
            if (!reply) return;
            xpc_dictionary_set_bool(reply, "ok", handle(request, reply));
            xpc_connection_send_message(xpc_dictionary_get_remote_connection(request), reply);
        }
    });
    xpc_connection_activate(peer);
}

int main(void) {
    xpc_main(acceptConnection);
}

#import <CommonCrypto/CommonDigest.h>
#import <Foundation/Foundation.h>
#import <Security/Security.h>
#import <unistd.h>
#import <xpc/xpc.h>

// Profile::parse와 동일하게 ID, 줄바꿈, HTTPS 원본을 순서대로 묶는다.
static bool matchesProfile(const char *account, const char *origin) {
    if (!account || !origin || strlen(account) != 36 || strlen(origin) > 512) {
        return false;
    }
    char input[36 + 1 + 512 + 1];
    int length = snprintf(input, sizeof(input), "%s\n%s", account, origin);
    if (length < 0 || (size_t)length >= sizeof(input)) return false;

    unsigned char digest[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256(input, (CC_LONG)length, digest);
    char hex[2 * CC_SHA256_DIGEST_LENGTH + 1];
    for (size_t i = 0; i < sizeof(digest); i++) {
        snprintf(hex + 2 * i, 3, "%02x", digest[i]);
    }
    return strcmp(hex, HSM_PROFILE_DIGEST) == 0;
}

static NSData *readCredential(const char *account) {
    // 기존 Mac 앱이 사용한 사용자 기본 키체인 한 곳만 검색한다.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    SecKeychainRef login = NULL;
    OSStatus status = SecKeychainCopyDomainDefault(kSecPreferencesDomainUser, &login);
#pragma clang diagnostic pop
    if (status != errSecSuccess || !login) return nil;
    NSDictionary *query = @{
        (__bridge id)kSecMatchSearchList: @[CFBridgingRelease(login)],
        (__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
        (__bridge id)kSecAttrService: @"com.homeservermonitor.desktop",
        (__bridge id)kSecAttrAccount: [NSString stringWithUTF8String:account],
        (__bridge id)kSecReturnData: @YES,
        (__bridge id)kSecMatchLimit: (__bridge id)kSecMatchLimitOne,
    };
    CFTypeRef result = NULL;
    status = SecItemCopyMatching((__bridge CFDictionaryRef)query, &result);
    id value = CFBridgingRelease(result);
    if (status != errSecSuccess || ![value isKindOfClass:[NSData class]]) return nil;
    return value;
}

static void answer(xpc_object_t request) {
    if (xpc_get_type(request) != XPC_TYPE_DICTIONARY) return;
    xpc_object_t reply = xpc_dictionary_create_reply(request);
    if (!reply) return;
    const char *account = xpc_dictionary_get_string(request, "account");
    const char *origin = xpc_dictionary_get_string(request, "origin");
    if (matchesProfile(account, origin)) {
        NSData *data = readCredential(account);
        if (data.length) xpc_dictionary_set_data(reply, "credential", data.bytes, data.length);
    }
    xpc_connection_send_message(xpc_dictionary_get_remote_connection(request), reply);
}

static void acceptConnection(xpc_connection_t peer) {
    // PID나 앱 이름으로 판단하지 않고 XPC가 메시지마다 서명 요건을 검사한다.
    if (xpc_connection_get_euid(peer) != geteuid() ||
        xpc_connection_set_peer_code_signing_requirement(peer, HSM_APP_REQUIREMENT) != 0) {
        xpc_connection_cancel(peer);
        return;
    }
    xpc_connection_set_event_handler(peer, ^(xpc_object_t request) {
        @autoreleasepool { answer(request); }
    });
    xpc_connection_activate(peer);
}

int main(void) {
    xpc_main(acceptConnection);
}

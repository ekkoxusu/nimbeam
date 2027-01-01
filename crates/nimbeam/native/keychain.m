#import <Foundation/Foundation.h>
#import <Security/Security.h>

static int32_t status_code(OSStatus status) {
    switch (status) {
    case errSecSuccess: return 0;
    case errSecItemNotFound: return -1;
    case errSecAuthFailed: case errSecInteractionNotAllowed: case errSecUserCanceled:
    case errSecNoAccessForItem: case errSecMissingEntitlement: return -2;
    case errSecParam: return -3;
    default: return -6;
    }
}

int32_t nimbeam_keys(uint32_t op, const uint8_t *account, uint64_t n,
                     const uint8_t *secret, uint64_t len, uint8_t *out, uint64_t cap) {
    @autoreleasepool {
        NSString *name = [[NSString alloc] initWithBytes:account length:n encoding:NSUTF8StringEncoding];
        if (!name.length || n > 256) return -3;
        NSMutableDictionary *query = [@{
            (__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
            (__bridge id)kSecAttrAccount: name,
            (__bridge id)kSecAttrService: @"dev.nimbeam.app"
        } mutableCopy];
        if (op == 2) return status_code(SecItemDelete((__bridge CFDictionaryRef)query));
        if (op == 1) {
            if (!len || len > 4096) return -4;
            NSData *data = [NSData dataWithBytesNoCopy:(void *)secret length:len freeWhenDone:NO];
            NSDictionary *attrs = @{
                (__bridge id)kSecValueData: data,
                (__bridge id)kSecAttrAccessible: (__bridge id)kSecAttrAccessibleAfterFirstUnlock
            };
            OSStatus status = SecItemUpdate((__bridge CFDictionaryRef)query, (__bridge CFDictionaryRef)attrs);
            if (status == errSecItemNotFound) {
                NSMutableDictionary *item = [query mutableCopy];
                [item addEntriesFromDictionary:attrs];
                status = SecItemAdd((__bridge CFDictionaryRef)item, NULL);
                if (status == errSecDuplicateItem)
                    status = SecItemUpdate((__bridge CFDictionaryRef)query, (__bridge CFDictionaryRef)attrs);
            }
            return status_code(status);
        }
        if (op == 3) {
            query[(__bridge id)kSecMatchLimit] = (__bridge id)kSecMatchLimitOne;
            query[(__bridge id)kSecReturnAttributes] = @YES;
            CFTypeRef result = NULL;
            OSStatus status = SecItemCopyMatching((__bridge CFDictionaryRef)query, &result);
            if (result) CFRelease(result);
            return status_code(status);
        }
        if (op != 0) return -6;
        query[(__bridge id)kSecReturnData] = @YES;
        query[(__bridge id)kSecMatchLimit] = (__bridge id)kSecMatchLimitOne;
        CFTypeRef result = NULL;
        OSStatus status = SecItemCopyMatching((__bridge CFDictionaryRef)query, &result);
        NSData *data = CFBridgingRelease(result);
        if (status != errSecSuccess) return status_code(status);
        if (![data isKindOfClass:NSData.class] || !data.length || data.length > cap) return -4;
        memcpy(out, data.bytes, data.length);
        return (int32_t)data.length;
    }
}

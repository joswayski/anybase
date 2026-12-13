#include <jni.h>
#include <climits>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <new>
#include <vector>
#include <dbm_bridge.h>

extern "C" DbmBridgeSession *dbm_bridge_mobile_session_create(const uint8_t *, size_t, char **);

namespace {

void scrub(uint8_t *buf, size_t len) {
    if (!buf || len == 0) return;
    volatile unsigned char *p = reinterpret_cast<volatile unsigned char *>(buf);
    while (len--) *p++ = 0;
}

struct BufferScrubber {
    uint8_t *stack;
    size_t stack_len;
    std::vector<uint8_t> *heap;
    ~BufferScrubber() {
        scrub(stack, stack_len);
        if (heap && !heap->empty()) {
            scrub(heap->data(), heap->size());
        }
    }
};

struct RustStringGuard {
    char *ptr;
    ~RustStringGuard() {
        if (ptr) dbm_bridge_response_free(ptr);
    }
};

void throwOom(JNIEnv *env, const char *message) {
    if (env->ExceptionCheck()) return;
    jclass oom = env->FindClass("java/lang/OutOfMemoryError");
    if (oom) {
        env->ThrowNew(oom, message);
        env->DeleteLocalRef(oom);
    }
}

jbyteArray bytes(JNIEnv *env, const char *text) {
    if (!text) return nullptr;
    const size_t len = strlen(text);
    if (len > static_cast<size_t>(INT32_MAX)) {
        throwOom(env, "Bridge response exceeds maximum JNI byte array size");
        return nullptr;
    }
    const auto size = static_cast<jsize>(len);
    jbyteArray result = env->NewByteArray(size);
    if (!result) return nullptr;
    if (size > 0) env->SetByteArrayRegion(result, 0, size, reinterpret_cast<const jbyte *>(text));
    return result;
}

jstring utf8String(JNIEnv *env, const char *text) {
    jbyteArray data = bytes(env, text);
    if (!data || env->ExceptionCheck()) {
        if (data) env->DeleteLocalRef(data);
        return nullptr;
    }
    jclass stringClass = env->FindClass("java/lang/String");
    if (!stringClass) {
        env->DeleteLocalRef(data);
        return nullptr;
    }
    jclass charsetsClass = env->FindClass("java/nio/charset/StandardCharsets");
    if (!charsetsClass) {
        env->DeleteLocalRef(stringClass);
        env->DeleteLocalRef(data);
        return nullptr;
    }
    jfieldID utf8Field = env->GetStaticFieldID(charsetsClass, "UTF_8", "Ljava/nio/charset/Charset;");
    jmethodID ctor = utf8Field ? env->GetMethodID(stringClass, "<init>", "([BLjava/nio/charset/Charset;)V") : nullptr;
    jobject utf8 = (utf8Field && ctor) ? env->GetStaticObjectField(charsetsClass, utf8Field) : nullptr;
    jstring result = nullptr;
    if (utf8 && !env->ExceptionCheck()) {
        result = static_cast<jstring>(env->NewObject(stringClass, ctor, data, utf8));
    }
    if (utf8) env->DeleteLocalRef(utf8);
    env->DeleteLocalRef(charsetsClass);
    env->DeleteLocalRef(stringClass);
    env->DeleteLocalRef(data);
    return result;
}

void throwIllegalState(JNIEnv *env, const char *message) {
    if (env->ExceptionCheck()) return;
    jstring msg = utf8String(env, message ? message : "Unable to create DBM session");
    if (env->ExceptionCheck()) {
        if (msg) env->DeleteLocalRef(msg);
        return;
    }
    jclass exClass = env->FindClass("java/lang/IllegalStateException");
    if (!exClass) {
        if (msg) env->DeleteLocalRef(msg);
        return;
    }
    jmethodID ctor = env->GetMethodID(exClass, "<init>", "(Ljava/lang/String;)V");
    if (ctor) {
        jthrowable ex = static_cast<jthrowable>(env->NewObject(exClass, ctor, msg));
        if (ex && !env->ExceptionCheck()) {
            env->Throw(ex);
        }
        if (ex) env->DeleteLocalRef(ex);
    }
    env->DeleteLocalRef(exClass);
    if (msg) env->DeleteLocalRef(msg);
}

}  // namespace

extern "C" JNIEXPORT jlong JNICALL Java_com_dbm_nativeapp_NativeBridge_create(JNIEnv *env, jobject, jbyteArray path) {
    if (!path) {
        throwIllegalState(env, "Session path is null");
        return 0;
    }
    char *error = nullptr;
    try {
        const jsize size = env->GetArrayLength(path);
        if (size < 0) {
            throwIllegalState(env, "Invalid session path length");
            return 0;
        }
        uint8_t stack[1024];
        std::vector<uint8_t> heap;
        uint8_t *buf = stack;
        if (size > static_cast<jsize>(sizeof(stack))) {
            heap.resize(static_cast<size_t>(size));
            buf = heap.data();
        }
        if (size > 0) {
            env->GetByteArrayRegion(path, 0, size, reinterpret_cast<jbyte *>(buf));
            if (env->ExceptionCheck()) return 0;
        }
        auto session = dbm_bridge_mobile_session_create(buf, static_cast<size_t>(size), &error);
        RustStringGuard errorGuard{error};
        error = nullptr;
        if (!session) {
            throwIllegalState(env, errorGuard.ptr);
        }
        return reinterpret_cast<jlong>(session);
    } catch (const std::bad_alloc &) {
        if (error) dbm_bridge_response_free(error);
        throwOom(env, "Out of memory creating DBM session");
        return 0;
    }
}

extern "C" JNIEXPORT jlong JNICALL Java_com_dbm_nativeapp_NativeBridge_createDemo(JNIEnv *, jobject) {
    return reinterpret_cast<jlong>(dbm_bridge_demo_session_create());
}

extern "C" JNIEXPORT jbyteArray JNICALL Java_com_dbm_nativeapp_NativeBridge_call(JNIEnv *env, jobject, jlong handle, jbyteArray request) {
    if (!request) return nullptr;
    char *response = nullptr;
    try {
        const jsize size = env->GetArrayLength(request);
        if (size < 0) return nullptr;
        uint8_t stack[1024];
        std::vector<uint8_t> heap;
        const size_t stackLen = size <= static_cast<jsize>(sizeof(stack)) ? static_cast<size_t>(size) : 0;
        BufferScrubber scrubber{stack, stackLen, &heap};
        uint8_t *buf = stack;
        if (size > static_cast<jsize>(sizeof(stack))) {
            heap.resize(static_cast<size_t>(size));
            buf = heap.data();
        }
        if (size > 0) {
            env->GetByteArrayRegion(request, 0, size, reinterpret_cast<jbyte *>(buf));
            if (env->ExceptionCheck()) return nullptr;
        }
        response = dbm_bridge_session_call(reinterpret_cast<DbmBridgeSession *>(handle), buf, static_cast<size_t>(size));
        RustStringGuard responseGuard{response};
        response = nullptr;
        return bytes(env, responseGuard.ptr);
    } catch (const std::bad_alloc &) {
        if (response) dbm_bridge_response_free(response);
        throwOom(env, "Out of memory in native bridge call");
        return nullptr;
    }
}

extern "C" JNIEXPORT void JNICALL Java_com_dbm_nativeapp_NativeBridge_free(JNIEnv *, jobject, jlong handle) {
    dbm_bridge_session_free(reinterpret_cast<DbmBridgeSession *>(handle));
}

#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreVideo/CoreVideo.h>
#import <CoreML/CoreML.h>
#import <Vision/Vision.h>
#import <math.h>
#import <stdint.h>
#import <stdlib.h>
#import <string.h>

static NSURL *russetDiscoverBiRefNetModelURL(void) {
    NSFileManager *fm = [NSFileManager defaultManager];
    NSMutableArray<NSURL *> *candidates = [NSMutableArray array];

    NSDictionary<NSString *, NSString *> *env = [[NSProcessInfo processInfo] environment];
    NSString *envRusset = env[@"RUSSET_BIREFNET_MODEL_PATH"];
    if (envRusset.length > 0) {
        [candidates addObject:[NSURL fileURLWithPath:envRusset]];
    }
    NSString *envPhotato = env[@"PHOTATO_BIREFNET_MODEL_PATH"];
    if (envPhotato.length > 0) {
        [candidates addObject:[NSURL fileURLWithPath:envPhotato]];
    }

    NSURL *resURL = [[NSBundle mainBundle] resourceURL];
    if (resURL != nil) {
        [candidates addObject:[resURL URLByAppendingPathComponent:@"Models/BiRefNetLite.mlmodelc" isDirectory:YES]];
        [candidates addObject:[resURL URLByAppendingPathComponent:@"BiRefNetLite.mlmodelc" isDirectory:YES]];
    }

    NSArray<NSURL *> *appSupports = [fm URLsForDirectory:NSApplicationSupportDirectory inDomains:NSUserDomainMask];
    NSURL *baseSupport = appSupports.firstObject;
    if (baseSupport == nil) {
        baseSupport = [[NSURL fileURLWithPath:NSHomeDirectory()]
            URLByAppendingPathComponent:@"Library/Application Support" isDirectory:YES];
    }
    for (NSString *folder in @[@"ForensicIntelligence", @"Russet", @"Photato"]) {
        NSURL *u = [[[baseSupport URLByAppendingPathComponent:folder isDirectory:YES]
            URLByAppendingPathComponent:@"Models" isDirectory:YES]
            URLByAppendingPathComponent:@"BiRefNetLite.mlmodelc" isDirectory:YES];
        [candidates addObject:u];
    }

    for (NSURL *url in candidates) {
        BOOL isDir = NO;
        if ([fm fileExistsAtPath:url.path isDirectory:&isDir] && isDir) {
            return url;
        }
    }
    return nil;
}

static CGImageRef russetMakeWhiteFlattenedCGImage(const uint8_t *rgba, uint32_t width, uint32_t height) {
    size_t n = (size_t)width * (size_t)height;
    uint8_t *flat = (uint8_t *)malloc(n * 4);
    if (!flat) return NULL;
    for (size_t i = 0; i < n; i++) {
        size_t p = i * 4;
        float a = (float)rgba[p + 3] * (1.0f / 255.0f);
        float inv = 255.0f * (1.0f - a);
        int r = (int)lroundf((float)rgba[p] * a + inv);
        int g = (int)lroundf((float)rgba[p + 1] * a + inv);
        int b = (int)lroundf((float)rgba[p + 2] * a + inv);
        flat[p] = (uint8_t)(r < 0 ? 0 : (r > 255 ? 255 : r));
        flat[p + 1] = (uint8_t)(g < 0 ? 0 : (g > 255 ? 255 : g));
        flat[p + 2] = (uint8_t)(b < 0 ? 0 : (b > 255 ? 255 : b));
        flat[p + 3] = 255;
    }
    NSData *data = [NSData dataWithBytesNoCopy:flat length:n * 4 freeWhenDone:YES];
    CGDataProviderRef provider = CGDataProviderCreateWithCFData((__bridge CFDataRef)data);
    CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
    CGImageRef cg = CGImageCreate(
        width, height, 8, 32, (size_t)width * 4,
        cs,
        (CGBitmapInfo)kCGImageAlphaNoneSkipLast,
        provider, NULL, true, kCGRenderingIntentDefault
    );
    CGColorSpaceRelease(cs);
    CGDataProviderRelease(provider);
    return cg;
}

int russet_macos_birefnet_installed(void) {
    @autoreleasepool {
        return russetDiscoverBiRefNetModelURL() != nil ? 1 : 0;
    }
}

int russet_macos_vision_masks(
    const uint8_t *rgba,
    uint32_t width,
    uint32_t height,
    float *out_instance,
    float *out_person
) {
    if (!rgba || !out_instance || !out_person || width == 0 || height == 0) {
        return 0;
    }
    size_t n = (size_t)width * (size_t)height;
    memset(out_instance, 0, n * sizeof(float));
    memset(out_person, 0, n * sizeof(float));

    @autoreleasepool {
        CGImageRef cg = russetMakeWhiteFlattenedCGImage(rgba, width, height);
        if (!cg) return 0;

        VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithCGImage:cg options:@{}];
        NSMutableArray<VNRequest *> *requests = [NSMutableArray array];

        VNGeneratePersonSegmentationRequest *personReq = [[VNGeneratePersonSegmentationRequest alloc] init];
        personReq.qualityLevel = VNGeneratePersonSegmentationRequestQualityLevelAccurate;
        personReq.outputPixelFormat = kCVPixelFormatType_OneComponent8;
        [requests addObject:personReq];

        id instReqObj = nil;
        if (@available(macOS 14.0, *)) {
            VNGenerateForegroundInstanceMaskRequest *instReq = [[VNGenerateForegroundInstanceMaskRequest alloc] init];
            instReqObj = instReq;
            [requests addObject:instReq];
        }

        NSError *err = nil;
        [handler performRequests:requests error:&err];
        int flags = 0;

        if (@available(macOS 14.0, *)) {
            VNGenerateForegroundInstanceMaskRequest *instReq = (VNGenerateForegroundInstanceMaskRequest *)instReqObj;
            VNInstanceMaskObservation *obs = instReq.results.firstObject;
            if (obs != nil && obs.allInstances.count > 0) {
                NSError *maskErr = nil;
                CVPixelBufferRef buf = [obs generateScaledMaskForImageForInstances:obs.allInstances
                                                                 fromRequestHandler:handler
                                                                              error:&maskErr];
                if (buf != NULL) {
                    if (CVPixelBufferGetWidth(buf) == width &&
                        CVPixelBufferGetHeight(buf) == height &&
                        CVPixelBufferGetPixelFormatType(buf) == kCVPixelFormatType_OneComponent32Float &&
                        CVPixelBufferLockBaseAddress(buf, kCVPixelBufferLock_ReadOnly) == kCVReturnSuccess) {
                        const uint8_t *base = (const uint8_t *)CVPixelBufferGetBaseAddress(buf);
                        size_t stride = CVPixelBufferGetBytesPerRow(buf);
                        if (base != NULL) {
                            for (uint32_t y = 0; y < height; y++) {
                                const float *row = (const float *)(base + (size_t)y * stride);
                                float *dst = out_instance + (size_t)y * width;
                                for (uint32_t x = 0; x < width; x++) {
                                    float v = row[x];
                                    dst[x] = isfinite(v) ? (v < 0.0f ? 0.0f : (v > 1.0f ? 1.0f : v)) : 0.0f;
                                }
                            }
                            flags |= 1;
                        }
                        CVPixelBufferUnlockBaseAddress(buf, kCVPixelBufferLock_ReadOnly);
                    }
                    CVPixelBufferRelease(buf);
                }
            }
        }

        VNPixelBufferObservation *pObs = personReq.results.firstObject;
        if (pObs != nil) {
            CVPixelBufferRef buf = pObs.pixelBuffer;
            size_t bw = CVPixelBufferGetWidth(buf);
            size_t bh = CVPixelBufferGetHeight(buf);
            if (bw > 0 && bh > 0 &&
                CVPixelBufferLockBaseAddress(buf, kCVPixelBufferLock_ReadOnly) == kCVReturnSuccess) {
                const uint8_t *base = (const uint8_t *)CVPixelBufferGetBaseAddress(buf);
                size_t stride = CVPixelBufferGetBytesPerRow(buf);
                if (base != NULL) {
                    for (uint32_t y = 0; y < height; y++) {
                        size_t sy = ((size_t)y * bh) / height;
                        if (sy >= bh) sy = bh - 1;
                        const uint8_t *srcRow = base + sy * stride;
                        float *dst = out_person + (size_t)y * width;
                        for (uint32_t x = 0; x < width; x++) {
                            size_t sx = ((size_t)x * bw) / width;
                            if (sx >= bw) sx = bw - 1;
                            dst[x] = (float)srcRow[sx] * (1.0f / 255.0f);
                        }
                    }
                    flags |= 2;
                }
                CVPixelBufferUnlockBaseAddress(buf, kCVPixelBufferLock_ReadOnly);
            }
        }

        CGImageRelease(cg);
        return flags;
    }
}

static MLModel *russetCachedBiRefNetModel(void) {
    static MLModel *cached = nil;
    static NSString *cachedPath = nil;
    static NSObject *lockObj = nil;
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        lockObj = [[NSObject alloc] init];
    });
    @synchronized (lockObj) {
        NSURL *url = russetDiscoverBiRefNetModelURL();
        if (url == nil) return nil;
        if (cached != nil && [cachedPath isEqualToString:url.path]) {
            return cached;
        }
        MLModelConfiguration *cfg = [[MLModelConfiguration alloc] init];
        // BiRefNet-Lite Swin rank-5 window ops execute fastest and most reliably on Apple Silicon AMX CPU (~0.75s).
        cfg.computeUnits = MLComputeUnitsCPUOnly;
        NSError *err = nil;
        MLModel *model = [MLModel modelWithContentsOfURL:url configuration:cfg error:&err];
        if (model == nil || err != nil) {
            return nil;
        }
        cached = model;
        cachedPath = [url.path copy];
        return cached;
    }
}

int russet_macos_birefnet_matte(
    const uint8_t *rgba,
    uint32_t width,
    uint32_t height,
    float *out_mask
) {
    if (!rgba || !out_mask || width == 0 || height == 0) {
        return 0;
    }
    @autoreleasepool {
        MLModel *model = russetCachedBiRefNetModel();
        if (model == nil) return 0;

        const int side = 1024;
        const size_t plane = (size_t)side * (size_t)side;
        NSError *err = nil;
        MLMultiArray *arr = [[MLMultiArray alloc]
            initWithShape:@[@1, @3, @(side), @(side)]
                 dataType:MLMultiArrayDataTypeFloat32
                    error:&err];
        if (arr == nil || err != nil) return 0;

        float *ptr = (float *)arr.dataPointer;
        const float meanR = 0.485f, meanG = 0.456f, meanB = 0.406f;
        const float invStdR = 1.0f / 0.229f, invStdG = 1.0f / 0.224f, invStdB = 1.0f / 0.225f;
        const float scaleY = (float)height / (float)side;
        const float scaleX = (float)width / (float)side;
        const int w = (int)width;
        const int h = (int)height;

        for (int y = 0; y < side; y++) {
            float sy = ((float)y + 0.5f) * scaleY - 0.5f;
            int y0 = (int)floorf(sy);
            if (y0 < 0) y0 = 0;
            if (y0 >= h) y0 = h - 1;
            int y1 = y0 + 1 < h ? y0 + 1 : h - 1;
            float fy = sy - (float)y0;
            if (fy < 0.0f) fy = 0.0f;
            if (fy > 1.0f) fy = 1.0f;
            size_t row0 = (size_t)y0 * (size_t)w;
            size_t row1 = (size_t)y1 * (size_t)w;
            size_t dstRow = (size_t)y * (size_t)side;

            for (int x = 0; x < side; x++) {
                float sx = ((float)x + 0.5f) * scaleX - 0.5f;
                int x0 = (int)floorf(sx);
                if (x0 < 0) x0 = 0;
                if (x0 >= w) x0 = w - 1;
                int x1 = x0 + 1 < w ? x0 + 1 : w - 1;
                float fx = sx - (float)x0;
                if (fx < 0.0f) fx = 0.0f;
                if (fx > 1.0f) fx = 1.0f;

                float w00 = (1.0f - fx) * (1.0f - fy);
                float w10 = fx * (1.0f - fy);
                float w01 = (1.0f - fx) * fy;
                float w11 = fx * fy;

                size_t i00 = (row0 + (size_t)x0) * 4;
                size_t i10 = (row0 + (size_t)x1) * 4;
                size_t i01 = (row1 + (size_t)x0) * 4;
                size_t i11 = (row1 + (size_t)x1) * 4;

                float a00 = (float)rgba[i00 + 3] * (1.0f / 255.0f), inv00 = 1.0f - a00;
                float a10 = (float)rgba[i10 + 3] * (1.0f / 255.0f), inv10 = 1.0f - a10;
                float a01 = (float)rgba[i01 + 3] * (1.0f / 255.0f), inv01 = 1.0f - a01;
                float a11 = (float)rgba[i11 + 3] * (1.0f / 255.0f), inv11 = 1.0f - a11;

                float r = ((float)rgba[i00] * (1.0f / 255.0f) * a00 + inv00) * w00
                        + ((float)rgba[i10] * (1.0f / 255.0f) * a10 + inv10) * w10
                        + ((float)rgba[i01] * (1.0f / 255.0f) * a01 + inv01) * w01
                        + ((float)rgba[i11] * (1.0f / 255.0f) * a11 + inv11) * w11;
                float g = ((float)rgba[i00 + 1] * (1.0f / 255.0f) * a00 + inv00) * w00
                        + ((float)rgba[i10 + 1] * (1.0f / 255.0f) * a10 + inv10) * w10
                        + ((float)rgba[i01 + 1] * (1.0f / 255.0f) * a01 + inv01) * w01
                        + ((float)rgba[i11 + 1] * (1.0f / 255.0f) * a11 + inv11) * w11;
                float b = ((float)rgba[i00 + 2] * (1.0f / 255.0f) * a00 + inv00) * w00
                        + ((float)rgba[i10 + 2] * (1.0f / 255.0f) * a10 + inv10) * w10
                        + ((float)rgba[i01 + 2] * (1.0f / 255.0f) * a01 + inv01) * w01
                        + ((float)rgba[i11 + 2] * (1.0f / 255.0f) * a11 + inv11) * w11;

                size_t pos = dstRow + (size_t)x;
                ptr[pos] = (r - meanR) * invStdR;
                ptr[plane + pos] = (g - meanG) * invStdG;
                ptr[2 * plane + pos] = (b - meanB) * invStdB;
            }
        }

        MLDictionaryFeatureProvider *feat = [[MLDictionaryFeatureProvider alloc]
            initWithDictionary:@{@"image": arr} error:&err];
        if (feat == nil || err != nil) return 0;

        id<MLFeatureProvider> outFeat = [model predictionFromFeatures:feat error:&err];
        if (outFeat == nil || err != nil) return 0;

        MLMultiArray *logits = [outFeat featureValueForName:@"mask_logits"].multiArrayValue;
        if (logits == nil) return 0;

        const float *lptr = (const float *)logits.dataPointer;
        float *probs = (float *)malloc(plane * sizeof(float));
        if (!probs) return 0;
        for (size_t i = 0; i < plane; i++) {
            float v = lptr[i];
            probs[i] = isfinite(v) ? (1.0f / (1.0f + expf(-v))) : 0.0f;
        }

        const float invScaleY = (float)side / (float)height;
        const float invScaleX = (float)side / (float)width;
        for (int y = 0; y < h; y++) {
            float sy = ((float)y + 0.5f) * invScaleY - 0.5f;
            int y0 = (int)floorf(sy);
            if (y0 < 0) y0 = 0;
            if (y0 >= side) y0 = side - 1;
            int y1 = y0 + 1 < side ? y0 + 1 : side - 1;
            float fy = sy - (float)y0;
            if (fy < 0.0f) fy = 0.0f;
            if (fy > 1.0f) fy = 1.0f;
            size_t sRow0 = (size_t)y0 * (size_t)side;
            size_t sRow1 = (size_t)y1 * (size_t)side;
            size_t dRow = (size_t)y * (size_t)w;

            for (int x = 0; x < w; x++) {
                float sx = ((float)x + 0.5f) * invScaleX - 0.5f;
                int x0 = (int)floorf(sx);
                if (x0 < 0) x0 = 0;
                if (x0 >= side) x0 = side - 1;
                int x1 = x0 + 1 < side ? x0 + 1 : side - 1;
                float fx = sx - (float)x0;
                if (fx < 0.0f) fx = 0.0f;
                if (fx > 1.0f) fx = 1.0f;

                float p00 = probs[sRow0 + (size_t)x0];
                float p10 = probs[sRow0 + (size_t)x1];
                float p01 = probs[sRow1 + (size_t)x0];
                float p11 = probs[sRow1 + (size_t)x1];
                out_mask[dRow + (size_t)x] = (p00 * (1.0f - fx) + p10 * fx) * (1.0f - fy)
                                           + (p01 * (1.0f - fx) + p11 * fx) * fy;
            }
        }
        free(probs);
        return 1;
    }
}

int russet_macos_compile_mlpackage(const char *src_mlpackage, const char *dst_mlmodelc) {
    if (!src_mlpackage || !dst_mlmodelc) return 0;
    @autoreleasepool {
        NSURL *srcURL = [NSURL fileURLWithPath:[NSString stringWithUTF8String:src_mlpackage]];
        NSURL *dstURL = [NSURL fileURLWithPath:[NSString stringWithUTF8String:dst_mlmodelc]];
        NSError *err = nil;
        NSURL *compiled = [MLModel compileModelAtURL:srcURL error:&err];
        if (compiled == nil || err != nil) return 0;
        NSFileManager *fm = [NSFileManager defaultManager];
        if ([fm fileExistsAtPath:dstURL.path]) {
            [fm removeItemAtURL:dstURL error:nil];
        }
        BOOL ok = [fm copyItemAtURL:compiled toURL:dstURL error:&err];
        return ok ? 1 : 0;
    }
}

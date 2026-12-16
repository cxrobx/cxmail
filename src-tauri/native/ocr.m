// Linked exclusively into cxmail-extract. The only input is the bounded
// byte buffer passed from stdin. No URL, OCR service or sender-supplied path.
#import <Foundation/Foundation.h>
#import <Vision/Vision.h>
#import <ImageIO/ImageIO.h>
#import <CoreGraphics/CoreGraphics.h>

static const size_t maxEdge = 1800;

static NSString *recognize(CGImageRef image) {
    VNRecognizeTextRequest *request = [[VNRecognizeTextRequest alloc] init];
    request.recognitionLevel = VNRequestTextRecognitionLevelFast;
    request.usesLanguageCorrection = NO;
    VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithCGImage:image options:@{}];
    if (![handler performRequests:@[request] error:nil]) return @"";
    NSMutableArray *lines = [NSMutableArray array];
    for (VNRecognizedTextObservation *obs in request.results) {
        VNRecognizedText *candidate = [obs topCandidates:1].firstObject;
        if (candidate.string.length)
            [lines addObject:[candidate.string stringByReplacingOccurrencesOfString:@"\f" withString:@" "]];
        if (lines.count >= 500) break;
    }
    return [lines componentsJoinedByString:@"\n"];
}

static CGImageRef renderPage(CGPDFPageRef page) {
    if (!page) return NULL;
    CGRect box = CGPDFPageGetBoxRect(page, kCGPDFMediaBox);
    CGFloat w = box.size.width, h = box.size.height;
    if (!isfinite(w) || !isfinite(h) || w < 1 || h < 1 || w > 100000 || h > 100000) return NULL;
    if (CGPDFPageGetRotationAngle(page) % 180) { CGFloat temp = w; w = h; h = temp; }
    CGFloat scale = maxEdge / MAX(w, h);
    size_t width = MAX(1, floor(w*scale)), height = MAX(1, floor(h*scale));
    CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
    CGContextRef context = CGBitmapContextCreate(NULL, width, height, 8, 0, space, (CGBitmapInfo)kCGImageAlphaNoneSkipLast);
    CGColorSpaceRelease(space);
    if (!context) return NULL;
    CGRect rect = CGRectMake(0,0,width,height);
    CGContextSetRGBFillColor(context,1,1,1,1);
    CGContextFillRect(context,rect);
    CGContextConcatCTM(context, CGPDFPageGetDrawingTransform(page,kCGPDFMediaBox,rect,0,true));
    CGContextDrawPDFPage(context,page);
    CGImageRef image = CGBitmapContextCreateImage(context);
    CGContextRelease(context);
    return image;
}

int cxmail_ocr(const unsigned char *bytes, size_t size) {
    @autoreleasepool {
        @try {
            NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:size freeWhenDone:NO];
            NSMutableArray *pages = [NSMutableArray array];
            if (size > 5 && !memcmp(bytes,"%PDF-",5)) {
                CGDataProviderRef provider = CGDataProviderCreateWithCFData((__bridge CFDataRef)data);
                if (!provider) return 3;
                CGPDFDocumentRef doc = CGPDFDocumentCreateWithProvider(provider);
                CGDataProviderRelease(provider);
                if (!doc) return 3;
                size_t n = MIN(CGPDFDocumentGetNumberOfPages(doc), 6);
                for (size_t i = 1; i <= n; i++) {
                    @autoreleasepool {
                        CGImageRef image = renderPage(CGPDFDocumentGetPage(doc,i));
                        [pages addObject:image ? recognize(image) : @""];
                        if (image) CGImageRelease(image);
                    }
                }
                CGPDFDocumentRelease(doc);
            } else {
                CGImageSourceRef source = CGImageSourceCreateWithData((__bridge CFDataRef)data,NULL);
                if (!source) return 3;
                NSDictionary *opts = @{(id)kCGImageSourceCreateThumbnailFromImageAlways:@YES,
                    (id)kCGImageSourceThumbnailMaxPixelSize:@(maxEdge),
                    (id)kCGImageSourceCreateThumbnailWithTransform:@YES};
                CGImageRef image = CGImageSourceCreateThumbnailAtIndex(source,0,(__bridge CFDictionaryRef)opts);
                CFRelease(source);
                if (!image) return 3;
                [pages addObject:recognize(image)];
                CGImageRelease(image);
            }
            NSData *output = [[pages componentsJoinedByString:@"\f"] dataUsingEncoding:NSUTF8StringEncoding];
            if (!output.length || output.length > 400000) return 3;
            return fwrite(output.bytes, 1, output.length, stdout) == output.length && !fflush(stdout) ? 0 : 1;
        } @catch (NSException *exception) { return 3; }
    }
}

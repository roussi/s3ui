#include <CoreGraphics/CoreGraphics.h>
#include <math.h>
#include <stdint.h>

// The caller owns the source and pixel buffers for the duration of this call.
bool s3ui_pdf_page(const uint8_t *source, size_t length, size_t index,
                   uint8_t *pixels, size_t edge, size_t *width, size_t *height,
                   size_t *pages) {
    CGDataProviderRef data = CGDataProviderCreateWithData(NULL, source, length, NULL);
    if (!data) return false;
    CGPDFDocumentRef document = CGPDFDocumentCreateWithProvider(data);
    CGDataProviderRelease(data);
    if (!document) return false;

    bool ok = false;
    *pages = CGPDFDocumentGetNumberOfPages(document);
    CGPDFPageRef page = CGPDFDocumentIsUnlocked(document) && index < *pages
        ? CGPDFDocumentGetPage(document, index + 1) : NULL;
    if (page) {
        CGRect box = CGPDFPageGetBoxRect(page, kCGPDFCropBox);
        CGFloat w = CGRectGetWidth(box), h = CGRectGetHeight(box);
        if (CGPDFPageGetRotationAngle(page) % 180 != 0) {
            CGFloat swap = w;
            w = h;
            h = swap;
        }
        if (isfinite(w) && isfinite(h) && w > 0 && h > 0) {
            CGFloat largest = fmax(w, h);
            *width = (size_t)fmax(1, round(edge * (w / largest)));
            *height = (size_t)fmax(1, round(edge * (h / largest)));
            CGColorSpaceRef colors = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
            if (colors) {
                CGContextRef bitmap = CGBitmapContextCreate(pixels, *width, *height,
                    8, *width * 4, colors, kCGBitmapByteOrder32Little | kCGImageAlphaNoneSkipFirst);
                CGColorSpaceRelease(colors);
                if (bitmap) {
                    CGRect bounds = CGRectMake(0, 0, *width, *height);
                    CGContextSetRGBFillColor(bitmap, 1, 1, 1, 1);
                    CGContextFillRect(bitmap, bounds);
                    // Quartz centers a page at its original size in a larger target.
                    // Scale the context so the PDF fills the bitmap at preview resolution.
                    CGContextScaleCTM(bitmap, *width / w, *height / h);
                    CGContextConcatCTM(bitmap,
                        CGPDFPageGetDrawingTransform(page, kCGPDFCropBox,
                            CGRectMake(0, 0, w, h), 0, true));
                    CGContextDrawPDFPage(bitmap, page);
                    CGContextRelease(bitmap);
                    // The RGB context skips alpha. GPUI needs opaque BGRA.
                    for (size_t i = 3; i < *width * *height * 4; i += 4) pixels[i] = 255;
                    ok = true;
                }
            }
        }
    }
    CGPDFDocumentRelease(document);
    return ok;
}

#import <PDFKit/PDFKit.h>

size_t s3ui_pdf_find(const uint8_t *source, size_t length, const uint8_t *query,
                     size_t query_length, size_t *matches, size_t capacity) {
    @autoreleasepool {
        NSData *bytes = [NSData dataWithBytesNoCopy:(void *)source
                                             length:length freeWhenDone:NO];
        PDFDocument *document = [[PDFDocument alloc] initWithData:bytes];
        NSString *needle = [[NSString alloc] initWithBytes:query length:query_length
                                                  encoding:NSUTF8StringEncoding];
        if (!document || !needle.length) return 0;
        size_t found = 0;
        size_t page_count = MIN(document.pageCount, capacity);
        for (size_t index = 0; index < page_count; index++) {
            @autoreleasepool {
                NSString *text = [document pageAtIndex:index].string;
                if (text && [text rangeOfString:needle options:NSCaseInsensitiveSearch].location != NSNotFound) {
                    matches[found++] = index;
                }
            }
        }
        return found;
    }
}

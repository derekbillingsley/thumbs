#import <AppKit/AppKit.h>

// Run only on a disposable macOS CI runner. This exercises the real pasteboard
// and moves one generated file to the runner's Trash.
extern char *thumbs_transfer(const char *const *, size_t, int);
extern char *thumbs_trash(const char *);
extern void thumbs_free_error(char *);

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        NSFileManager *fm = NSFileManager.defaultManager;
        NSURL *dir = [[NSURL fileURLWithPath:NSTemporaryDirectory() isDirectory:YES]
            URLByAppendingPathComponent:NSUUID.UUID.UUIDString isDirectory:YES];
        NSError *error = nil;
        if (![fm createDirectoryAtURL:dir withIntermediateDirectories:NO attributes:nil error:&error]) {
            NSLog(@"%@", error); return 1;
        }
        NSArray<NSURL *> *files = @[[dir URLByAppendingPathComponent:@"first image.png"],
                                    [dir URLByAppendingPathComponent:@"écran 2.webp"]];
        for (NSURL *file in files) {
            if (![[NSData data] writeToURL:file options:NSDataWritingWithoutOverwriting error:&error]) {
                NSLog(@"%@", error); return 1;
            }
        }
        const char *paths[] = { files[0].fileSystemRepresentation, files[1].fileSystemRepresentation };
        char *message = thumbs_transfer(paths, 2, 0);
        if (message) { NSLog(@"Copy: %s", message); thumbs_free_error(message); return 1; }
        NSArray<NSURL *> *actual = [NSPasteboard.generalPasteboard readObjectsForClasses:@[NSURL.class]
            options:@{NSPasteboardURLReadingFileURLsOnlyKey:@YES}];
        if (![actual isEqualToArray:files]) { NSLog(@"Unexpected file URLs: %@", actual); return 1; }
        message = thumbs_trash(paths[0]);
        if (message) { NSLog(@"Trash: %s", message); thumbs_free_error(message); return 1; }
        if ([fm fileExistsAtPath:files[0].path] || ![fm fileExistsAtPath:files[1].path]) return 1;
        return [fm removeItemAtURL:dir error:&error] ? 0 : 1;
    }
}

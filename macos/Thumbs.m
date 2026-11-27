#import <AppKit/AppKit.h>
#include <stdlib.h>
#include <string.h>

// Returned errors belong to Rust and are released with thumbs_free_error.
static char *failure(NSString *message) {
    return strdup(message.UTF8String ?: "macOS file operation failed");
}
void thumbs_free_error(char *error) { free(error); }

static NSURL *fileURL(const char *path) {
    return [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
}

char *thumbs_trash(const char *path) {
    @autoreleasepool {
        NSError *error = nil;
        if (![NSFileManager.defaultManager trashItemAtURL:fileURL(path)
                resultingItemURL:NULL error:&error]) {
            return failure(error.localizedDescription);
        }
        return NULL;
    }
}

static void (*folderOpened)(const char *);
static void (*dragEnded)(void);
static NSEvent *mouseDrag;

@interface ThumbsIntegration : NSObject <NSDraggingSource>
@end

@implementation ThumbsIntegration
- (NSDragOperation)draggingSession:(NSDraggingSession *)session
        sourceOperationMaskForDraggingContext:(NSDraggingContext)context {
    return NSDragOperationCopy;
}
- (void)draggingSession:(NSDraggingSession *)session endedAtPoint:(NSPoint)point
        operation:(NSDragOperation)operation {
    mouseDrag = nil;
    dragEnded();
}
- (void)openThumbsFolder:(NSPasteboard *)pasteboard userData:(NSString *)data
        error:(NSString **)error {
    NSArray<NSURL *> *urls = [pasteboard readObjectsForClasses:@[NSURL.class]
        options:@{NSPasteboardURLReadingFileURLsOnlyKey: @YES}];
    if (!urls.count) {
        // Some Services clients send the legacy filename-list representation.
        NSArray *names = [pasteboard propertyListForType:@"NSFilenamesPboardType"];
        NSMutableArray *folders = [NSMutableArray array];
        if ([names isKindOfClass:NSArray.class]) {
            for (id name in names) {
                if ([name isKindOfClass:NSString.class])
                    [folders addObject:[NSURL fileURLWithPath:name]];
            }
        }
        urls = folders;
    }
    for (NSURL *url in urls) {
        NSNumber *directory = nil;
        if ([url getResourceValue:&directory forKey:NSURLIsDirectoryKey error:NULL]
                && directory.boolValue) {
            folderOpened(url.fileSystemRepresentation);
            [NSApp activateIgnoringOtherApps:YES];
            return;
        }
    }
    if (error) *error = @"Select a folder in Finder.";
}
@end

static ThumbsIntegration *integration;
static id eventMonitor;

void thumbs_install(void (*openFolder)(const char *), void (*endDrag)(void)) {
    folderOpened = openFolder;
    dragEnded = endDrag;
    integration = [ThumbsIntegration new];
    NSApp.servicesProvider = integration;
    // Winit redraws after dispatching mouse input. Retain the actual initiating
    // drag event, since NSApp.currentEvent may be a redraw when egui calls back.
    eventMonitor = [NSEvent addLocalMonitorForEventsMatchingMask:
            NSEventMaskLeftMouseDragged | NSEventMaskLeftMouseUp | NSEventMaskLeftMouseDown
        handler:^NSEvent *(NSEvent *event) {
            mouseDrag = event.type == NSEventTypeLeftMouseDragged ? event : nil;
            return event;
        }];
}

char *thumbs_transfer(const char *const *paths, size_t count, int drag) {
    @autoreleasepool {
        if (!NSThread.isMainThread || !count) return failure(@"Select at least one image.");
        NSMutableArray<NSURL *> *urls = [NSMutableArray arrayWithCapacity:count];
        for (size_t i = 0; i < count; i++) {
            NSURL *url = fileURL(paths[i]);
            if (![url checkResourceIsReachableAndReturnError:NULL])
                return failure([@"File is unavailable: " stringByAppendingString:url.path]);
            [urls addObject:url];
        }
        if (!drag) {
            NSPasteboard *board = NSPasteboard.generalPasteboard;
            [board clearContents];
            return [board writeObjects:urls] ? NULL : failure(@"Could not copy files to the pasteboard.");
        }
        NSEvent *event = mouseDrag;
        NSView *view = event.window.contentView;
        if (!view || !(NSEvent.pressedMouseButtons & 1))
            return failure(@"The mouse was released before the drag started.");
        NSPoint point = [view convertPoint:event.locationInWindow fromView:nil];
        NSRect frame = NSMakeRect(point.x - 16, point.y - 16, 32, 32);
        NSMutableArray<NSDraggingItem *> *items = [NSMutableArray arrayWithCapacity:count];
        for (NSURL *url in urls) {
            NSDraggingItem *item = [[NSDraggingItem alloc] initWithPasteboardWriter:url];
            [item setDraggingFrame:frame contents:[NSWorkspace.sharedWorkspace iconForFile:url.path]];
            [items addObject:item];
        }
        @try {
            NSDraggingSession *session = [view beginDraggingSessionWithItems:items event:event source:integration];
            session.draggingFormation = NSDraggingFormationStack;
        } @catch (NSException *exception) {
            return failure(exception.reason);
        }
        return NULL;
    }
}

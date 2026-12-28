// Gives a Mac without a second monitor a made-up one while it runs, for scripts/check-screens.mjs.
// clang -fobjc-arc -framework Foundation -framework CoreGraphics scripts/second-display.m -o second-display
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>

@interface CGVirtualDisplayDescriptor : NSObject
@property(strong) dispatch_queue_t queue;
@property(strong) NSString *name;
@property unsigned int maxPixelsWide, maxPixelsHigh, serialNum, productID, vendorID;
@property CGSize sizeInMillimeters;
@end

@interface CGVirtualDisplayMode : NSObject
- (instancetype)initWithWidth:(unsigned int)width height:(unsigned int)height refreshRate:(double)rate;
@end

@interface CGVirtualDisplaySettings : NSObject
@property unsigned int hiDPI;
@property(strong) NSArray<CGVirtualDisplayMode *> *modes;
@end

@interface CGVirtualDisplay : NSObject
@property(readonly) CGDirectDisplayID displayID;
- (instancetype)initWithDescriptor:(CGVirtualDisplayDescriptor *)descriptor;
- (BOOL)applySettings:(CGVirtualDisplaySettings *)settings;
@end

int main(void) {
  @autoreleasepool {
    CGVirtualDisplayDescriptor *descriptor = [NSClassFromString(@"CGVirtualDisplayDescriptor") new];
    descriptor.queue = dispatch_get_main_queue();
    descriptor.name = @"Second display";
    descriptor.maxPixelsWide = 1280;
    descriptor.maxPixelsHigh = 720;
    descriptor.sizeInMillimeters = CGSizeMake(600, 340);
    descriptor.serialNum = descriptor.productID = descriptor.vendorID = 1;
    CGVirtualDisplay *display =
        [[NSClassFromString(@"CGVirtualDisplay") alloc] initWithDescriptor:descriptor];
    CGVirtualDisplaySettings *settings = [NSClassFromString(@"CGVirtualDisplaySettings") new];
    settings.modes = @[ [[NSClassFromString(@"CGVirtualDisplayMode") alloc] initWithWidth:1280
                                                                                   height:720
                                                                              refreshRate:60] ];
    if (!display || ![display applySettings:settings]) {
      fprintf(stderr, "no second display\n");
      return 1;
    }
    printf("display %u\n", display.displayID);
    fflush(stdout);
    CFRunLoopRun();
  }
}

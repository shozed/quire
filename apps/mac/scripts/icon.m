// Puts an icon made with Icon Composer into the catalogue that macOS reads an app's icon from, so that
// it draws the icon itself: in glass, and in light, dark, clear and tinted. Xcode's actool does the
// same, but it only comes with the whole of Xcode; this asks CoreUI, which is what actool asks too.
// It knows as much of Icon Composer's format as Quire's icon needs, and stops at anything else.
// Usage: icon <Name.icon> <Assets.car>

#import <Foundation/Foundation.h>
#import <dlfcn.h>
#import <objc/message.h>

@interface CSIGenerator : NSObject
- (instancetype)initWithRawData:(NSData *)data pixelFormat:(uint32_t)format layout:(short)layout;
- (instancetype)initWithColorNamed:(NSString *)name
                      colorSpaceID:(NSUInteger)space
                        components:(NSArray *)components;
- (instancetype)initWithGradientNamed:(NSString *)name
                                 type:(NSInteger)type
                           startPoint:(CGPoint)start
                             endPoint:(CGPoint)end
                           colorNames:(NSArray *)colors
                           colorStops:(NSArray *)stops;
- (instancetype)initWithLayerStackData:(NSData *)data type:(NSInteger)type withCanvasSize:(CGSize)size;
- (void)setName:(NSString *)name;
- (void)setIsVectorBased:(BOOL)vector;
- (void)setScaleFactor:(unsigned)scale;
- (void)setUtiType:(NSString *)type;
- (void)addLayerReference:(id)layer;
- (NSData *)CSIRepresentationWithCompression:(BOOL)compress;
@end

@interface CUIRenditionKey : NSObject
+ (instancetype)renditionKeyWithKeyList:(const uint16_t *)list;
@end

@interface CUIRenditionLayerReference : NSObject
@property(copy) NSString *layerName, *gradientOrColorName;
@property(strong) CUIRenditionKey *referenceKey;
@property CGRect frame;
@property double opacity, translucency, shadowOpacity, refractionStrength, refractionHeight;
@property BOOL hasLightingEffects, hasSpecular, gathersSpecularByElement;
@property NSInteger shadowStyle, specularPlacement;
@end

@interface CUIMutableCommonAssetStorage : NSObject
- (instancetype)initWithPath:(NSString *)path;
- (void)setKeyFormatData:(NSData *)data;
- (void)setStorageVersion:(unsigned)version;
- (void)setSchemaVersion:(unsigned)version;
- (void)setColorSpaceID:(unsigned)space;
- (void)setKeySemantics:(int)semantics;
- (void)setDeploymentPlatform:(NSString *)platform;
- (void)setDeploymentPlatformVersion:(NSString *)version;
- (void)setRenditionCount:(unsigned)count;
- (void)setAppearanceIdentifier:(uint16_t)identifier forName:(NSString *)name;
- (void)setRenditionKey:(const uint16_t *)key hotSpot:(CGPoint)spot forName:(const char *)name;
- (BOOL)setAsset:(NSData *)asset forKey:(NSData *)key;
- (BOOL)writeToDiskAndCompact:(BOOL)compact;
@end

// The parts of a key that say what a thing in the catalogue is, and the kinds of thing there are.
enum { Element = 1, Part = 2, Appearance = 7, Scale = 12, Identifier = 17 };
enum { Vector = 181, Color = 217, Stack = 245, Group = 246, Gradient = 247 };
static const uint32_t FORMAT[] = {Appearance, Element, Part, Identifier, 9, 10, 14, Scale, 24, 19, 18};

static CUIMutableCommonAssetStorage *catalogue;
static NSString *icon;
static unsigned count;

static void stop(NSString *why) {
    fprintf(stderr, "icon: %s\n", why.UTF8String);
    exit(1);
}

/// Stops if something has more to it than the names here, each of which may differ between looks.
static void only(NSDictionary *thing, NSArray *names) {
    for (NSString *key in thing) {
        NSString *name = [key stringByReplacingOccurrencesOfString:@"-specializations" withString:@""];
        if (![names containsObject:name]) stop([@"does not know what to do with " stringByAppendingString:key]);
    }
}

/// The number that stands for a name in keys.
static uint16_t identifier(NSString *name) {
    uint32_t hash = 2166136261;
    for (const char *byte = name.UTF8String; *byte; byte++) hash = (hash ^ (uint8_t)*byte) * 16777619;
    return (uint16_t)(hash ^ hash >> 16) | 1;
}

/// Puts a thing into the catalogue under its name, for one appearance or, with 0, for all.
static void add(CSIGenerator *thing, NSString *name, uint16_t part, uint16_t appearance) {
    static NSMutableDictionary *names;
    names = names ?: [NSMutableDictionary new];
    uint16_t number = identifier(name);
    NSString *taken = names[@(number)];
    if (taken && ![taken isEqual:name]) stop([NSString stringWithFormat:@"%@ and %@ clash", taken, name]);
    names[@(number)] = name;

    uint16_t key[sizeof FORMAT / sizeof *FORMAT] = {appearance, 85, part, number, 0, 0, 0, 1};
    NSData *asset = [thing CSIRepresentationWithCompression:YES];
    if (!asset || ![catalogue setAsset:asset forKey:[NSData dataWithBytes:key length:sizeof key]])
        stop([@"could not add " stringByAppendingString:name]);
    const uint16_t facet[] = {Element, 85, Part, part, Identifier, number, 0, 0};
    [catalogue setRenditionKey:facet hotSpot:CGPointMake(0, 0) forName:name.UTF8String];
    count++;
}

static Class class(NSString *name) {
    Class found = NSClassFromString(name);
    if (!found) stop([@"this macOS has no " stringByAppendingString:name]);
    return found;
}

/// Adds a color written like `extended-srgb:0.2,0.4,0.6,1`, and returns its name.
static NSString *color(NSString *text) {
    static NSMutableDictionary *colors;
    colors = colors ?: [NSMutableDictionary new];
    if (colors[text]) return colors[text];
    NSDictionary *spaces = @{@"srgb": @1, @"display-p3": @3, @"extended-srgb": @4, @"extended-gray": @6};
    NSArray *halves = [text componentsSeparatedByString:@":"];
    NSNumber *space = spaces[halves[0]];
    if (halves.count != 2 || !space) stop([@"unknown color " stringByAppendingString:text]);
    NSMutableArray *components = [NSMutableArray new];
    for (NSString *part in [halves[1] componentsSeparatedByString:@","]) [components addObject:@(part.doubleValue)];
    NSString *name = [NSString stringWithFormat:@"%@_Assets/Color-%lu", icon, colors.count + 1];
    add([[class(@"CSIGenerator") alloc] initWithColorNamed:name colorSpaceID:space.unsignedIntegerValue components:components], name, Color, 0);
    return colors[text] = name;
}

/// Adds what something is filled with, and returns its name. A gradient runs from the top to the bottom.
static NSString *fill(NSDictionary *value) {
    static unsigned gradients;
    if (![value isKindOfClass:NSDictionary.class]) stop([NSString stringWithFormat:@"unknown fill %@", value]);
    if (value[@"solid"]) return color(value[@"solid"]);
    NSArray *ends = value[@"linear-gradient"];
    if (ends.count != 2 || value.count != 1) stop([NSString stringWithFormat:@"unknown fill %@", value]);
    NSArray *names = @[ color(ends[0]), color(ends[1]) ];
    NSString *name = [NSString stringWithFormat:@"%@_Assets/Gradient-%u", icon, ++gradients];
    add([[class(@"CSIGenerator") alloc] initWithGradientNamed:name type:1 startPoint:CGPointMake(0.5, 0)
                                                     endPoint:CGPointMake(0.5, 1) colorNames:names colorStops:@[ @0, @1 ]],
        name, Gradient, 0);
    return name;
}

/// What `name` is in one look: its own value for it, or else the one for every look.
static id special(NSDictionary *from, NSString *name, NSString *look) {
    id value = from[name];
    for (NSDictionary *one in from[[name stringByAppendingString:@"-specializations"]]) {
        if ([one[@"appearance"] isEqual:look]) return one[@"value"];
        if (!one[@"appearance"]) value = one[@"value"];
    }
    return value;
}

static CUIRenditionLayerReference *layer(NSString *name, uint16_t part) {
    CUIRenditionLayerReference *layer = [class(@"CUIRenditionLayerReference") new];
    const uint16_t key[] = {Element, 85, Part, part, Identifier, identifier(name), 0, 0};
    layer.layerName = name;
    layer.referenceKey = [class(@"CUIRenditionKey") renditionKeyWithKeyList:key];
    layer.opacity = 1;
    return layer;
}

/// Where something is that was moved or resized in Icon Composer, which it is from its middle.
static CGRect moved(CGRect frame, NSDictionary *position) {
    if (!position) return frame;
    only(position, @[ @"scale", @"translation-in-points" ]);
    CGFloat scale = [position[@"scale"] ?: @1 doubleValue];
    NSArray *by = position[@"translation-in-points"] ?: @[ @0, @0 ];
    return CGRectMake(512 + (frame.origin.x - 512) * scale + [by[0] doubleValue],
                      512 + (frame.origin.y - 512) * scale + [by[1] doubleValue],
                      frame.size.width * scale, frame.size.height * scale);
}

/// Something made of layers, from the lowest to the highest.
static CSIGenerator *pile(NSArray *layers, NSInteger type, NSString *name, CGFloat side) {
    CSIGenerator *pile = [[class(@"CSIGenerator") alloc] initWithLayerStackData:nil type:type withCanvasSize:CGSizeMake(side, side)];
    pile.name = name;
    [pile setScaleFactor:1];
    for (id layer in layers) [pile addLayerReference:layer];
    return pile;
}

/// Adds the whole icon as it is in one look.
static void look(NSDictionary *document, NSString *look, uint16_t appearance) {
    NSMutableArray *groups = [NSMutableArray new];
    only(document, @[ @"fill", @"groups", @"supported-platforms", @"color-space-for-untagged-svg-colors" ]);
    for (NSDictionary *group in [document[@"groups"] reverseObjectEnumerator]) {
        only(group, @[ @"name", @"layers", @"shadow", @"specular", @"translucency", @"position" ]);
        NSMutableArray *layers = [NSMutableArray new];
        for (NSDictionary *one in [group[@"layers"] reverseObjectEnumerator]) {
            only(one, @[ @"name", @"image-name", @"glass", @"fill", @"position" ]);
            NSString *file = [one[@"image-name"] stringByDeletingPathExtension];
            CUIRenditionLayerReference *part = layer([NSString stringWithFormat:@"%@_Assets/%@", icon, file], Vector);
            CGRect frame = moved(CGRectMake(0, 0, 1024, 1024), special(one, @"position", look));
            part.frame = moved(frame, special(group, @"position", look));
            part.hasLightingEffects = [one[@"glass"] boolValue];
            NSDictionary *own = special(one, @"fill", look);
            if (own) part.gradientOrColorName = fill(own);
            [layers addObject:part];
        }
        NSString *name = [NSString stringWithFormat:@"%@/%@", icon, group[@"name"]];
        add(pile(layers, 1020, @"IconGroup", 0), name, Group, appearance);

        CUIRenditionLayerReference *whole = layer(name, Group);
        NSDictionary *shadow = special(group, @"shadow", look), *through = special(group, @"translucency", look);
        NSNumber *kind = @{@"none": @0, @"layer-color": @2, @"neutral": @3}[shadow[@"kind"] ?: @"none"];
        if (!kind) stop([@"unknown shadow " stringByAppendingString:shadow[@"kind"]]);
        whole.shadowStyle = kind.integerValue;
        whole.shadowOpacity = [shadow[@"opacity"] doubleValue];
        whole.translucency = [through[@"enabled"] boolValue] ? [through[@"value"] doubleValue] : 0;
        whole.hasSpecular = [special(group, @"specular", look) boolValue];
        whole.gathersSpecularByElement = YES;
        whole.specularPlacement = 1;
        [groups addObject:whole];
    }
    NSDictionary *ground = special(document, @"fill", look);
    [groups insertObject:layer(fill(ground), ground[@"solid"] ? Color : Gradient) atIndex:0];
    CSIGenerator *stack = pile(groups, 1019, [icon stringByAppendingString:@".iconstack"], 1024);
    [stack setUtiType:@"public.layeredimage"];
    add(stack, icon, Stack, appearance);
}

int main(int argc, char **argv) {
    @autoreleasepool {
        if (argc != 3) stop(@"usage: icon <Name.icon> <Assets.car>");
        NSString *folder = @(argv[1]);
        icon = folder.lastPathComponent.stringByDeletingPathExtension;
        NSData *json = [NSData dataWithContentsOfFile:[folder stringByAppendingPathComponent:@"icon.json"]];
        NSDictionary *document = json ? [NSJSONSerialization JSONObjectWithData:json options:0 error:nil] : nil;
        if (!document) stop([@"cannot read " stringByAppendingString:folder]);

        dlopen("/System/Library/PrivateFrameworks/CoreUI.framework/CoreUI", RTLD_NOW);
        [NSFileManager.defaultManager removeItemAtPath:@(argv[2]) error:nil];
        catalogue = [[class(@"CUIMutableCommonAssetStorage") alloc] initWithPath:@(argv[2])];
        uint32_t head[] = {'kfmt', 0, sizeof FORMAT / sizeof *FORMAT};
        NSMutableData *format = [NSMutableData dataWithBytes:head length:sizeof head];
        [format appendBytes:FORMAT length:sizeof FORMAT];
        [catalogue setKeyFormatData:format];
        [catalogue setStorageVersion:17];
        [catalogue setSchemaVersion:2];
        [catalogue setColorSpaceID:1];
        [catalogue setKeySemantics:1];
        [catalogue setDeploymentPlatform:@"macosx"];
        [catalogue setDeploymentPlatformVersion:@"26.0"];
        NSDictionary *looks = @{@"NSAppearanceNameSystem": @0, @"NSAppearanceNameDarkAqua": @1,
                                @"NSAppearanceNameAqua": @8, @"ISAppearanceTintable": @10};
        for (NSString *name in looks) [catalogue setAppearanceIdentifier:[looks[name] intValue] forName:name];

        for (NSDictionary *group in document[@"groups"]) for (NSDictionary *one in group[@"layers"]) {
            NSString *file = one[@"image-name"];
            NSData *drawing = [NSData dataWithContentsOfFile:[NSString stringWithFormat:@"%@/Assets/%@", folder, file]];
            if (!drawing || ![file.pathExtension isEqual:@"svg"]) stop([@"cannot use " stringByAppendingString:file]);
            CSIGenerator *image = [[class(@"CSIGenerator") alloc] initWithRawData:drawing pixelFormat:'SVG ' layout:9];
            image.name = @"image.svg";
            image.isVectorBased = YES;
            add(image, [NSString stringWithFormat:@"%@_Assets/%@", icon, file.stringByDeletingPathExtension], Vector, 0);
        }
        look(document, @"light", 8);
        look(document, @"dark", 1);
        look(document, @"tinted", 10);
        [catalogue setRenditionCount:count];
        if (![catalogue writeToDiskAndCompact:YES]) stop(@"could not write the catalogue");
    }
}

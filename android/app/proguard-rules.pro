# JNA (liaisons UniFFI du cœur Rust) : classes appelées par réflexion.
-dontwarn java.awt.**
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.** { public *; }
-keep class uniffi.titanfox_core_ffi.** { *; }

# kotlinx.serialization
-keepattributes *Annotation*, InnerClasses
-keepclassmembers class io.github.loicdelaunay.titanfox.** {
    *** Companion;
    kotlinx.serialization.KSerializer serializer(...);
}

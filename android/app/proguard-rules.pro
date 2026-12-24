# The bindings call the core through JNA, which finds classes, fields and
# methods by their names at run time.
-keep class com.sun.jna.** { *; }
-keep class * extends com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class io.generalpawz.lafamilia.core.** { *; }
-dontwarn java.awt.**

# Filament's native side looks its Java classes up by name.
-keep class com.google.android.filament.** { *; }

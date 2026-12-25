package io.generalpawz.lafamilia.ui

import android.content.Context
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Apps
import androidx.compose.material.icons.filled.Architecture
import androidx.compose.material.icons.filled.Autorenew
import androidx.compose.material.icons.filled.Ballot
import androidx.compose.material.icons.filled.Bookmarks
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.Cake
import androidx.compose.material.icons.filled.CalendarMonth
import androidx.compose.material.icons.filled.CalendarViewMonth
import androidx.compose.material.icons.filled.CardGiftcard
import androidx.compose.material.icons.filled.Checklist
import androidx.compose.material.icons.filled.Contacts
import androidx.compose.material.icons.filled.Description
import androidx.compose.material.icons.filled.DinnerDining
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.EmojiEvents
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.FitnessCenter
import androidx.compose.material.icons.filled.Groups
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.HourglassBottom
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.Inventory2
import androidx.compose.material.icons.filled.MedicalInformation
import androidx.compose.material.icons.filled.Medication
import androidx.compose.material.icons.filled.MeetingRoom
import androidx.compose.material.icons.filled.MonitorHeart
import androidx.compose.material.icons.filled.Psychology
import androidx.compose.material.icons.filled.People
import androidx.compose.material.icons.filled.Place
import androidx.compose.material.icons.filled.ProductionQuantityLimits
import androidx.compose.material.icons.filled.PushPin
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material.icons.filled.Redeem
import androidx.compose.material.icons.filled.Repeat
import androidx.compose.material.icons.filled.Restaurant
import androidx.compose.material.icons.filled.RestaurantMenu
import androidx.compose.material.icons.filled.RssFeed
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.ShoppingCart
import androidx.compose.material.icons.filled.SoupKitchen
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material.icons.filled.TaskAlt
import androidx.compose.material.icons.filled.ViewAgenda
import androidx.compose.material.icons.filled.ViewInAr
import androidx.compose.material.icons.filled.ViewWeek
import androidx.compose.material.icons.filled.WaterDrop
import androidx.compose.material.icons.filled.WbSunny
import androidx.compose.ui.graphics.vector.ImageVector

/** The icon of a module or section of the core's menu, by its id. */
fun navIcon(id: String): ImageVector = when (id) {
    "tasks" -> Icons.Filled.Checklist
    "tasks_my_day" -> Icons.Filled.WbSunny
    "tasks_all" -> Icons.Filled.TaskAlt
    "tasks_rotation" -> Icons.Filled.Autorenew
    "tasks_routines" -> Icons.Filled.Repeat
    "tasks_rewards" -> Icons.Filled.EmojiEvents
    "calendar" -> Icons.Filled.CalendarMonth
    "calendar_agenda" -> Icons.Filled.ViewAgenda
    "calendar_week" -> Icons.Filled.ViewWeek
    "calendar_month" -> Icons.Filled.CalendarViewMonth
    "calendar_birthdays" -> Icons.Filled.Cake
    "calendar_feeds" -> Icons.Filled.RssFeed
    "lists" -> Icons.Filled.Ballot
    "lists_shopping" -> Icons.Filled.ShoppingCart
    "lists_wishlists" -> Icons.Filled.CardGiftcard
    "lists_custom" -> Icons.Filled.Bookmarks
    "lists_gifts" -> Icons.Filled.Redeem
    "kitchen" -> Icons.Filled.Restaurant
    "kitchen_recipes" -> Icons.Filled.RestaurantMenu
    "kitchen_meal_plan" -> Icons.Filled.DinnerDining
    "kitchen_cook" -> Icons.Filled.SoupKitchen
    "kitchen_import" -> Icons.Filled.Download
    "home" -> Icons.Filled.Home
    "home_view_3d" -> Icons.Filled.ViewInAr
    "home_plan" -> Icons.Filled.Architecture
    "home_rooms" -> Icons.Filled.MeetingRoom
    "home_maintenance" -> Icons.Filled.Build
    "home_meters" -> Icons.Filled.Speed
    "home_manual" -> Icons.Filled.Info
    "inventory" -> Icons.Filled.Inventory2
    "inventory_places" -> Icons.Filled.Place
    "inventory_search" -> Icons.Filled.Search
    "inventory_scan" -> Icons.Filled.QrCodeScanner
    "inventory_expiring" -> Icons.Filled.HourglassBottom
    "inventory_low_stock" -> Icons.Filled.ProductionQuantityLimits
    "health" -> Icons.Filled.Favorite
    "health_overview" -> Icons.Filled.MonitorHeart
    "health_fitness" -> Icons.Filled.FitnessCenter
    "health_illness" -> Icons.Filled.Medication
    "health_cycle" -> Icons.Filled.WaterDrop
    "health_migraine" -> Icons.Filled.Psychology
    "health_emergency" -> Icons.Filled.MedicalInformation
    "family" -> Icons.Filled.Groups
    "family_members" -> Icons.Filled.People
    "family_board" -> Icons.Filled.PushPin
    "family_documents" -> Icons.Filled.Description
    "family_contacts" -> Icons.Filled.Contacts
    "family_activity" -> Icons.Filled.History
    else -> Icons.Filled.Apps
}

/** The name of a module or section: the text `nav_<id>`. */
fun navLabel(context: Context, id: String): String {
    val resource = context.resources.getIdentifier("nav_$id", "string", context.packageName)
    return if (resource != 0) context.getString(resource) else id
}

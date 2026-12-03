import { createRouter, createWebHashHistory } from "vue-router";

import DeviceWorkspace from "../pages/DeviceWorkspace.vue";
import SettingsPage from "../pages/SettingsPage.vue";

export const router = createRouter({
  history: createWebHashHistory(),
  routes: [
    {
      path: "/",
      redirect: "/mirror",
    },
    {
      path: "/commands",
      redirect: "/mirror",
    },
    {
      path: "/transfer",
      redirect: "/mirror",
    },
    {
      path: "/mirror",
      name: "mirror",
      component: DeviceWorkspace,
    },
    {
      path: "/settings",
      name: "settings",
      component: SettingsPage,
    },
    {
      path: "/about",
      redirect: "/settings",
    },
  ],
});

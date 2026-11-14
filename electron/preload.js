const { contextBridge, ipcRenderer } = require('electron');

contextBridge.exposeInMainWorld('phang', {
  pickVideos: () => ipcRenderer.invoke('phang:pickVideos'),
  loginTikTok: (accountId) => ipcRenderer.invoke('phang:loginTikTok', accountId),
  logoutTikTok: (accountId) => ipcRenderer.invoke('phang:logoutTikTok', accountId),
  fetchStreamKey: (accountId) => ipcRenderer.invoke('phang:fetchStreamKey', accountId),
  importProducts: (accountId) => ipcRenderer.invoke('phang:importProducts', accountId),
  pickImage: () => ipcRenderer.invoke('phang:pickImage'),
  openDataFolder: () => ipcRenderer.invoke('phang:openDataFolder'),
  openExternal: (url) => ipcRenderer.invoke('phang:openExternal', url),
});
